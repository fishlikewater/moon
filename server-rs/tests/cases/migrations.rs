use moon_server::db::migrations::LATEST_VERSION;
use moon_server::db::Db;
use sqlx::Row;

async fn room_columns(db: &Db) -> Vec<String> {
    sqlx::query("PRAGMA table_info(rooms)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect()
}

#[tokio::test]
async fn fresh_database_reaches_latest_version() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("fresh.db")).await.unwrap();

    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let tables: Vec<String> = sqlx::query("SELECT name FROM sqlite_master WHERE type = 'table'")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    for table in [
        "agents",
        "rooms",
        "room_members",
        "messages",
        "tasks",
        "task_events",
        "agent_runs",
        "discussions",
        "discussion_participants",
        "collaboration_batches",
        "collaboration_assignments",
        "agent_sessions",
        "app_settings",
        "message_attachments",
        "messages_fts",
        "tasks_fts",
        "sessions_fts",
    ] {
        assert!(tables.contains(&table.to_string()), "missing table {table}");
    }

    let columns = room_columns(&db).await;
    assert!(columns.contains(&"permission_mode".to_string()));
    assert!(columns.contains(&"discussion_max_rounds".to_string()));
    assert!(columns.contains(&"reply_mode".to_string()));
    assert!(columns.contains(&"workspace_dirs".to_string()));
    assert!(columns.contains(&"room_type".to_string()));

    let run_columns: Vec<String> = sqlx::query("PRAGMA table_info(agent_runs)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(run_columns.contains(&"token_count".to_string()));
    assert!(run_columns.contains(&"context_size".to_string()));

    let task_columns: Vec<String> = sqlx::query("PRAGMA table_info(tasks)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    for column in [
        "priority",
        "assignee_agent_id",
        "due_at",
        "scheduled_at",
    ] {
        assert!(
            task_columns.contains(&column.to_string()),
            "missing tasks.{column}"
        );
    }

    db.close().await;
}

#[tokio::test]
async fn reopening_does_not_reapply_migrations() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reopen.db");

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    db.close().await;
}

#[tokio::test]
async fn legacy_v9_database_is_upgraded_with_full_default() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.db");

    let db = Db::open(&path).await.unwrap();
    sqlx::raw_sql("ALTER TABLE rooms DROP COLUMN permission_mode; PRAGMA user_version = 9;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    assert!(room_columns(&db)
        .await
        .contains(&"permission_mode".to_string()));

    sqlx::query("INSERT INTO rooms (name, workspace_dir, created_at) VALUES (?, ?, ?)")
        .bind("legacy")
        .bind("E:/tmp/legacy")
        .bind(1_i64)
        .execute(db.pool())
        .await
        .unwrap();
    let mode: String = sqlx::query_scalar("SELECT permission_mode FROM rooms WHERE name = ?")
        .bind("legacy")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(mode, "full", "旧房间迁移后应保持完全访问");

    db.close().await;
}

#[tokio::test]
async fn existing_v10_room_gets_workspace_dirs_backfill() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v10-workspace.db");

    let db = Db::open(&path).await.unwrap();
    sqlx::query(
        "INSERT INTO rooms (name, workspace_dir, permission_mode, created_at) VALUES (?, ?, ?, ?)",
    )
    .bind("legacy-workspace")
    .bind("E:/tmp/repo")
    .bind("auto")
    .bind(3_i64)
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::raw_sql("UPDATE rooms SET workspace_dirs = NULL; PRAGMA user_version = 10;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let dirs: String = sqlx::query_scalar("SELECT workspace_dirs FROM rooms WHERE name = ?")
        .bind("legacy-workspace")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(dirs, "[\"E:/tmp/repo\"]");
    db.close().await;
}

#[tokio::test]
async fn existing_v10_permission_mode_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v10.db");

    let db = Db::open(&path).await.unwrap();
    sqlx::query(
        "INSERT INTO rooms (name, workspace_dir, permission_mode, created_at) VALUES (?, ?, ?, ?)",
    )
    .bind("plan-room")
    .bind("E:/tmp/plan")
    .bind("plan")
    .bind(2_i64)
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let mode: String = sqlx::query_scalar("SELECT permission_mode FROM rooms WHERE name = ?")
        .bind("plan-room")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(mode, "plan");
    db.close().await;
}

#[tokio::test]
async fn v12_adds_custom_harness_registry_and_agent_column() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v12.db");

    // 先造一条 v11 的既有智能体，验证升级不改旧数据。
    let db = Db::open(&path).await.unwrap();
    sqlx::query(
        "INSERT INTO agents (name, persona, harness, created_at) VALUES (?, ?, ?, ?)",
    )
    .bind("旧成员")
    .bind("人设")
    .bind("fake")
    .bind(1_i64)
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::raw_sql("PRAGMA user_version = 11;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let tables: Vec<String> =
        sqlx::query("SELECT name FROM sqlite_master WHERE type = 'table'")
            .fetch_all(db.pool())
            .await
            .unwrap()
            .iter()
            .map(|row| row.get::<String, _>("name"))
            .collect();
    assert!(tables.contains(&"custom_harnesses".to_string()));

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(agents)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(columns.contains(&"custom_harness_id".to_string()));

    // 注册表可插入，旧智能体的 harness 与绑定保持不变。
    sqlx::query(
        "INSERT INTO custom_harnesses (name, command, args_json, env_json, created_at)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind("gemini")
    .bind("gemini")
    .bind("[]")
    .bind("{}")
    .bind(2_i64)
    .execute(db.pool())
    .await
    .unwrap();

    let harness_text: String =
        sqlx::query_scalar("SELECT harness FROM agents WHERE name = ?")
            .bind("旧成员")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(harness_text, "fake");
    let binding: Option<i64> =
        sqlx::query_scalar("SELECT custom_harness_id FROM agents WHERE name = ?")
            .bind("旧成员")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(binding, None);

    // 幂等：再次打开不重复执行。
    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    db.close().await;
}

#[tokio::test]
async fn v14_adds_acp_capability_columns() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("v14.db")).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(custom_harnesses)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(columns.contains(&"capabilities_json".to_string()));
    assert!(columns.contains(&"probed_at".to_string()));
    db.close().await;
}

#[tokio::test]
async fn v21_backfills_reuse_and_context_watermarks_by_session_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v20.db");
    let db = Db::open(&path).await.unwrap();

    sqlx::raw_sql(
        r#"
        INSERT INTO agents (id, name, persona, harness, created_at)
        VALUES (1, '无会话ID', '人设', 'fake', 1),
               (2, '有会话ID', '人设', 'fake', 1);

        INSERT INTO rooms (id, name, workspace_dir, created_at)
        VALUES (1, '迁移房', 'E:/tmp/migrate', 1);

        INSERT INTO room_members (room_id, agent_id, reuse_session)
        VALUES (1, 1, 0), (1, 2, 0);

        INSERT INTO messages (room_id, seq, sender_type, status, content, created_at)
        VALUES (1, 1, 'user', 'final', '第一条', 1),
               (1, 2, 'user', 'final', '第二条', 1);

        INSERT INTO agent_sessions
          (room_id, agent_id, harness, harness_session_id, status, storage_dir, created_at)
        VALUES
          (1, 1, 'fake', NULL, 'active', 'room-1/agent-1/s-new', 1),
          (1, 2, 'fake', 'sess-2', 'active', 'room-1/agent-2/s-old', 1);
        "#,
    )
    .execute(db.pool())
    .await
    .unwrap();

    // 回到 v20：删掉 v21 新列，模拟升级前的数据库。
    let columns_before: Vec<String> = sqlx::query("PRAGMA table_info(agent_sessions)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        columns_before.contains(&"last_context_message_id".to_string()),
        "v21 应已添加列：{columns_before:?}"
    );
    sqlx::raw_sql(
        "ALTER TABLE agent_sessions DROP COLUMN last_context_message_id;
         PRAGMA user_version = 20;",
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let no_harness: i64 = sqlx::query_scalar(
        "SELECT last_context_message_id FROM agent_sessions WHERE agent_id = 1",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    let with_harness: i64 = sqlx::query_scalar(
        "SELECT last_context_message_id FROM agent_sessions WHERE agent_id = 2",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(no_harness, 0, "无 harness 会话应从 0 开始，允许 bootstrap");
    assert_eq!(with_harness, 2, "已有会话应跳过房间当前历史");

    let member_reuse: Vec<i64> =
        sqlx::query_scalar("SELECT reuse_session FROM room_members ORDER BY agent_id")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(member_reuse, vec![1, 1], "存量成员应回填默认复用");

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(agent_sessions)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(columns.contains(&"last_context_message_id".to_string()));
    db.close().await;
}

/// v26：agent_sessions.system_prompt_hash 只追加可空列，旧会话保持未投递。
#[tokio::test]
async fn v26_adds_system_prompt_hash_to_agent_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v25-sessions.db");
    let db = Db::open(&path).await.unwrap();
    sqlx::raw_sql(
        r#"
        INSERT INTO agents (id, name, persona, harness, created_at)
        VALUES (1, '旧成员', '人设', 'fake', 1);

        INSERT INTO rooms (id, name, workspace_dir, created_at)
        VALUES (1, '迁移房', 'E:/tmp/migrate', 1);

        INSERT INTO agent_sessions
          (room_id, agent_id, harness, harness_session_id, status, storage_dir,
           last_context_message_id, created_at)
        VALUES (1, 1, 'fake', 'sess-old', 'active', 'room-1/agent-1/s-old', 2, 1);

        PRAGMA user_version = 25;
        "#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let columns: Vec<String> = sqlx::query("PRAGMA table_info(agent_sessions)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(columns.contains(&"system_prompt_hash".to_string()));

    let hash: Option<String> = sqlx::query_scalar(
        "SELECT system_prompt_hash FROM agent_sessions WHERE harness_session_id = 'sess-old'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(hash, None, "旧会话尚未投递 system prompt");
    db.close().await;
}

/// v25：room_type 列对旧数据以默认值 group 回填（AC-001 兼容性）。
#[tokio::test]
async fn v25_adds_room_type_with_group_default_for_legacy_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v24-rooms.db");
    let db = Db::open(&path).await.unwrap();
    // 模拟 v24 时代的存量房间：插入后回退版本号，再重新打开触发 v25。
    sqlx::query(
        "INSERT INTO rooms (name, workspace_dir, permission_mode, created_at)
         VALUES (?, ?, ?, ?)",
    )
    .bind("legacy-room")
    .bind("E:/tmp/repo")
    .bind("auto")
    .bind(1_i64)
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::raw_sql("PRAGMA user_version = 24;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let room_type: String =
        sqlx::query_scalar("SELECT room_type FROM rooms WHERE name = ?")
            .bind("legacy-room")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(room_type, "group", "旧房间升级后应为普通房间");
    // 直聊按 agent_id 反查成员关系，v25 同步补单列索引。
    let index_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master
          WHERE type = 'index' AND name = 'idx_room_members_agent'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(index_count, 1, "room_members.agent_id 查询应有索引");
    db.close().await;
}

#[tokio::test]
async fn v34_adds_queue_message_id_and_replays() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v34.db");
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(room_queue_jobs)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        columns.contains(&"message_id".to_string()),
        "v34 应给 room_queue_jobs 加 message_id 列：{columns:?}"
    );

    // 幂等：回退到 v33 后重新打开，同一迁移可重放。
    sqlx::raw_sql("PRAGMA user_version = 33;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    db.close().await;
}

#[tokio::test]
async fn v35_adds_idempotency_and_failure_columns_and_replays() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v35.db");
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(messages)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        columns.contains(&"idempotency_key".to_string()),
        "v35 应给 messages 加 idempotency_key 列：{columns:?}"
    );

    let run_columns: Vec<String> = sqlx::query("PRAGMA table_info(agent_runs)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        run_columns.contains(&"failure_kind".to_string()),
        "v35 应给 agent_runs 加 failure_kind 列：{run_columns:?}"
    );

    let index_sql: Option<String> = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master
          WHERE type = 'index' AND name = 'idx_messages_room_idempotency'",
    )
    .fetch_optional(db.pool())
    .await
    .unwrap();
    let index_sql = index_sql.expect("v35 应创建幂等键唯一索引");
    assert!(
        index_sql.contains("unique") || index_sql.contains("UNIQUE"),
        "幂等键索引必须唯一：{index_sql}"
    );
    assert!(
        index_sql.contains("WHERE idempotency_key IS NOT NULL"),
        "幂等键索引必须是部分索引，空键不参与唯一约束：{index_sql}"
    );

    // 幂等：回退到 v34 后重新打开，同一迁移可重放。
    sqlx::raw_sql("PRAGMA user_version = 34;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    db.close().await;
}

#[tokio::test]
async fn v36_adds_usage_snapshot_columns_and_price_table_and_replays() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v36.db");
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let run_columns: Vec<String> = sqlx::query("PRAGMA table_info(agent_runs)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        run_columns.contains(&"model_id".to_string()),
        "v36 应给 agent_runs 加 model_id 列：{run_columns:?}"
    );
    assert!(
        run_columns.contains(&"model_price_micros".to_string()),
        "v36 应给 agent_runs 加 model_price_micros 列：{run_columns:?}"
    );

    let price_columns: Vec<String> = sqlx::query("PRAGMA table_info(model_prices)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert_eq!(
        price_columns,
        vec!["model_id", "price_per_million_micros", "updated_at"]
    );

    // 幂等：回退到 v35 后重新打开，同一迁移可重放。
    sqlx::raw_sql("PRAGMA user_version = 35;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    db.close().await;
}

/// v38：agents.skills_json 只追加可空列；旧行保持 NULL（全部技能），
/// 回退版本号后可安全重放。
#[tokio::test]
async fn v38_adds_agent_skills_json_and_keeps_legacy_rows_null() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v37-agents.db");
    let db = Db::open(&path).await.unwrap();
    sqlx::raw_sql(
        r#"
        INSERT INTO agents (name, persona, harness, created_at)
        VALUES ('旧成员', '人设', 'fake', 1);

        ALTER TABLE agents DROP COLUMN skills_json;
        PRAGMA user_version = 37;
        "#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(agents)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        columns.contains(&"skills_json".to_string()),
        "v38 应给 agents 加 skills_json 列：{columns:?}"
    );

    let skills: Option<String> =
        sqlx::query_scalar("SELECT skills_json FROM agents WHERE name = '旧成员'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(skills, None, "旧智能体绑定应为 NULL（全部技能）");

    // 幂等：回退到 v37 后重新打开，同一迁移可重放。
    sqlx::raw_sql("PRAGMA user_version = 37;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    db.close().await;
}

/// v39：agent_runs.model_attempts_json 只追加可空列；旧运行读作空数组，
/// 回退版本号后可安全重放。
#[tokio::test]
async fn v39_adds_model_attempts_json_and_decodes_legacy_runs_as_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v38-runs.db");
    let db = Db::open(&path).await.unwrap();
    sqlx::raw_sql(
        r#"
        INSERT INTO agents (name, persona, harness, created_at)
        VALUES ('旧成员', '人设', 'fake', 1);

        INSERT INTO rooms (name, workspace_dir, created_at)
        VALUES ('旧房间', '.', 1);

        INSERT INTO agent_runs (room_id, agent_id, status, prompt, created_at)
        VALUES (1, 1, 'succeeded', '旧运行', 1);

        ALTER TABLE agent_runs DROP COLUMN model_attempts_json;
        PRAGMA user_version = 38;
        "#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(agent_runs)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        columns.contains(&"model_attempts_json".to_string()),
        "v39 应给 agent_runs 加 model_attempts_json 列：{columns:?}"
    );

    let raw: Option<String> =
        sqlx::query_scalar("SELECT model_attempts_json FROM agent_runs WHERE id = 1")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(raw, None, "旧运行尝试链应为 NULL");

    let store = moon_server::store::RunStore::new(db.clone());
    let run = store.get_by_id(1).await.unwrap().expect("旧运行");
    assert!(
        run.model_attempts.is_empty(),
        "旧运行应解码为空尝试链：{:?}",
        run.model_attempts
    );

    // 幂等：回退到 v38 后重新打开，同一迁移可重放。
    sqlx::raw_sql("PRAGMA user_version = 38;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    db.close().await;
}

/// v40：agents.status 只追加带默认值的列；旧智能体读作 active，
/// 回退版本号后可安全重放。
#[tokio::test]
async fn v40_adds_agent_status_defaulting_legacy_rows_to_active() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v39-agents.db");
    let db = Db::open(&path).await.unwrap();
    sqlx::raw_sql(
        r#"
        INSERT INTO agents (name, persona, harness, created_at)
        VALUES ('旧成员', '人设', 'fake', 1);

        ALTER TABLE agents DROP COLUMN status;
        PRAGMA user_version = 39;
        "#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(agents)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        columns.contains(&"status".to_string()),
        "v40 应给 agents 加 status 列：{columns:?}"
    );

    let status: String = sqlx::query_scalar("SELECT status FROM agents WHERE name = '旧成员'")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(status, "active", "旧智能体状态应为 active");

    let store = moon_server::store::AgentStore::new(db.clone());
    let agent = store.list().await.unwrap().into_iter().next().expect("旧成员");
    assert_eq!(
        agent.status,
        moon_server::domain::agent::AgentStatus::Active,
        "旧智能体应解码为 active"
    );

    // 幂等：回退到 v39 后重新打开，同一迁移可重放。
    sqlx::raw_sql("PRAGMA user_version = 39;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    db.close().await;
}

/// v41：agent_routines 表与到期索引；回退版本并删表后可安全重建。
#[tokio::test]
async fn v41_creates_agent_routines_table_and_due_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v41-routines.db");
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(agent_routines)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    for column in [
        "agent_id",
        "room_id",
        "name",
        "cron",
        "prompt",
        "enabled",
        "last_triggered_at",
        "last_status",
        "last_error",
        "next_run_at",
    ] {
        assert!(
            columns.contains(&column.to_string()),
            "v41 应包含 {column} 列：{columns:?}"
        );
    }

    let indexes: Vec<String> = sqlx::query("PRAGMA index_list(agent_routines)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        indexes.contains(&"idx_agent_routines_due".to_string()),
        "v41 应创建到期扫描索引：{indexes:?}"
    );

    // 回退到 v40 并删表，模拟旧库升级；重开必须重建表与索引。
    sqlx::raw_sql("DROP TABLE agent_routines; PRAGMA user_version = 40;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let rebuilt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agent_routines")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(rebuilt, 0);
    db.close().await;
}

/// v42：rooms.no_mention_mode 从旧 reply_mode 回填，重放不覆盖显式 all。
#[tokio::test]
async fn v42_adds_no_mention_mode_and_backfills_legacy_reply_mode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v42-no-mention.db");
    let db = Db::open(&path).await.unwrap();
    sqlx::raw_sql(
        r#"
        INSERT INTO rooms (name, workspace_dir, reply_mode, created_at)
        VALUES ('广播房', 'E:/tmp/all', 'mentions', 1),
               ('主持房', 'E:/tmp/mod', 'moderator', 2);
        ALTER TABLE rooms DROP COLUMN no_mention_mode;
        PRAGMA user_version = 41;
        "#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let columns = room_columns(&db).await;
    assert!(
        columns.contains(&"no_mention_mode".to_string()),
        "v42 应给 rooms 加 no_mention_mode 列：{columns:?}"
    );

    let modes: Vec<(String, String)> =
        sqlx::query_as("SELECT name, no_mention_mode FROM rooms ORDER BY id")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(
        modes,
        vec![
            ("广播房".to_string(), "mentioned".to_string()),
            ("主持房".to_string(), "moderator".to_string()),
        ],
        "旧 reply_mode 应映射为 mentions→mentioned、moderator→moderator"
    );

    // 幂等：回退版本后重放，不得把显式设置的新模式重置回默认值。
    sqlx::raw_sql(
        "UPDATE rooms SET no_mention_mode = 'all' WHERE name = '广播房'; PRAGMA user_version = 41;",
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let broadcast: String =
        sqlx::query_scalar("SELECT no_mention_mode FROM rooms WHERE name = '广播房'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(broadcast, "all", "重放不得覆盖显式 all");
    db.close().await;
}

/// v43：消息线程标记、软删时间与按线程区分的活跃会话唯一索引。
#[tokio::test]
async fn v43_adds_thread_columns_and_per_thread_active_session_index() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("threads.db")).await.unwrap();

    let message_columns: Vec<String> = sqlx::query("PRAGMA table_info(messages)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(message_columns.contains(&"thread_root_id".to_string()));
    assert!(message_columns.contains(&"deleted_at".to_string()));

    let session_columns: Vec<String> = sqlx::query("PRAGMA table_info(agent_sessions)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(session_columns.contains(&"thread_root_id".to_string()));

    let index_sql: String = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = 'idx_agent_sessions_active'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert!(
        index_sql.contains("COALESCE(thread_root_id, 0)"),
        "活跃会话唯一索引必须按线程区分：{index_sql}"
    );
    db.close().await;
}

/// v44：委派单步的等待指针、轮次概述与指派计时/返工列。
#[tokio::test]
async fn v44_adds_collaboration_step_columns_and_replays() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("collaboration-steps.db");
    let db = Db::open(&path).await.unwrap();

    let batch_columns: Vec<(String, Option<String>)> =
        sqlx::query("PRAGMA table_info(collaboration_batches)")
            .fetch_all(db.pool())
            .await
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row.get::<String, _>("name"),
                    row.get::<Option<String>, _>("dflt_value"),
                )
            })
            .collect();
    for column in ["awaiting_step", "pending_assignment_id", "round_summary"] {
        assert!(
            batch_columns.iter().any(|(name, _)| name == column),
            "missing collaboration_batches.{column}"
        );
    }
    assert_eq!(
        batch_columns
            .iter()
            .find(|(name, _)| name == "awaiting_step")
            .and_then(|(_, default)| default.as_deref()),
        Some("0")
    );
    assert_eq!(
        batch_columns
            .iter()
            .find(|(name, _)| name == "round_summary")
            .and_then(|(_, default)| default.as_deref()),
        Some("''")
    );

    let assignment_columns: Vec<(String, Option<String>)> =
        sqlx::query("PRAGMA table_info(collaboration_assignments)")
            .fetch_all(db.pool())
            .await
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row.get::<String, _>("name"),
                    row.get::<Option<String>, _>("dflt_value"),
                )
            })
            .collect();
    for column in ["started_at", "attempt", "feedback"] {
        assert!(
            assignment_columns.iter().any(|(name, _)| name == column),
            "missing collaboration_assignments.{column}"
        );
    }
    assert_eq!(
        assignment_columns
            .iter()
            .find(|(name, _)| name == "attempt")
            .and_then(|(_, default)| default.as_deref()),
        Some("1")
    );

    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    sqlx::raw_sql("PRAGMA user_version = 43;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let batch_columns: Vec<String> = sqlx::query("PRAGMA table_info(collaboration_batches)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(batch_columns.contains(&"awaiting_step".to_string()));
    db.close().await;
}


/// v45：interactions 表、状态 CHECK、`(run_id, request_id)` 唯一约束与
/// 房间状态索引；回退版本并删表后可安全重放。
#[tokio::test]
async fn v45_creates_interactions_table_with_unique_request_and_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("interactions.db");
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(interactions)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    for column in [
        "room_id",
        "run_id",
        "request_id",
        "kind",
        "payload_json",
        "status",
        "decision_json",
        "created_at",
        "resolved_at",
        "expires_at",
    ] {
        assert!(
            columns.contains(&column.to_string()),
            "v45 应包含 interactions.{column}：{columns:?}"
        );
    }

    let index_sql: Option<String> = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master
          WHERE type = 'index' AND name = 'idx_interactions_room_status'",
    )
    .fetch_optional(db.pool())
    .await
    .unwrap();
    let index_sql = index_sql.expect("v45 应创建房间状态索引");
    assert!(
        index_sql.contains("room_id, status, created_at"),
        "索引必须覆盖房间状态查询：{index_sql}"
    );

    sqlx::raw_sql(
        r#"
        INSERT INTO agents (id, name, persona, harness, created_at)
        VALUES (1, '成员', '人设', 'fake', 1);
        INSERT INTO rooms (id, name, workspace_dir, created_at)
        VALUES (1, '房间', '.', 1);
        INSERT INTO agent_runs (id, room_id, agent_id, status, prompt, created_at)
        VALUES (1, 1, 1, 'running', '任务', 1);
        INSERT INTO interactions
          (room_id, run_id, request_id, kind, payload_json, status, created_at, expires_at)
        VALUES (1, 1, 'req-1', 'permission', '{}', 'pending', 1, 300000);
        "#,
    )
    .execute(db.pool())
    .await
    .unwrap();

    // 同一运行的同一请求只能有一行。
    let duplicate = sqlx::query(
        "INSERT INTO interactions
           (room_id, run_id, request_id, kind, payload_json, status, created_at, expires_at)
         VALUES (1, 1, 'req-1', 'permission', '{}', 'pending', 1, 300000)",
    )
    .execute(db.pool())
    .await;
    assert!(duplicate.is_err(), "重复 (run_id, request_id) 必须被唯一约束拒绝");

    // 状态只允许六种取值。
    let invalid_status = sqlx::query(
        "INSERT INTO interactions
           (room_id, run_id, request_id, kind, payload_json, status, created_at, expires_at)
         VALUES (1, 1, 'req-2', 'permission', '{}', 'unknown', 1, 300000)",
    )
    .execute(db.pool())
    .await;
    assert!(invalid_status.is_err(), "非法状态必须被 CHECK 拒绝");

    // 回退到 v44 并删表，模拟旧库升级；重开必须重建表与索引。
    sqlx::raw_sql("DROP TABLE interactions; PRAGMA user_version = 44;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let rebuilt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM interactions")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(rebuilt, 0);
    db.close().await;
}

/// v46：读位表主键、级联删除与旧库回退升级。
#[tokio::test]
async fn v46_creates_room_read_state_with_composite_primary_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("read-state.db");
    let db = Db::open(&path).await.unwrap();

    let columns: Vec<(String, i64)> = sqlx::query("PRAGMA table_info(room_read_state)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get::<String, _>("name"), row.get::<i64, _>("pk")))
        .collect();
    for column in [
        "room_id",
        "principal",
        "last_read_seq",
        "last_read_message_id",
        "updated_at",
    ] {
        assert!(
            columns.iter().any(|(name, _)| name == column),
            "v46 应包含 room_read_state.{column}：{columns:?}"
        );
    }
    let primary_key: Vec<(String, i64)> = columns
        .into_iter()
        .filter(|(_, pk)| *pk > 0)
        .collect();
    assert_eq!(primary_key.len(), 2, "主键应为 (room_id, principal)");

    sqlx::raw_sql(
        "INSERT INTO rooms (id, name, workspace_dir, created_at)
         VALUES (1, '读位房', '.', 1);
         INSERT INTO room_read_state
           (room_id, principal, last_read_seq, last_read_message_id, updated_at)
         VALUES (1, 'user', 3, 10, 1);",
    )
    .execute(db.pool())
    .await
    .unwrap();

    let duplicate = sqlx::query(
        "INSERT INTO room_read_state
           (room_id, principal, last_read_seq, last_read_message_id, updated_at)
         VALUES (1, 'user', 4, 11, 2)",
    )
    .execute(db.pool())
    .await;
    assert!(
        duplicate.is_err(),
        "重复 (room_id, principal) 必须被主键拒绝"
    );

    // 删除房间级联清理读位。
    sqlx::query("DELETE FROM rooms WHERE id = 1")
        .execute(db.pool())
        .await
        .unwrap();
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM room_read_state")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(remaining, 0);

    // 回退到 v45 并删表，模拟旧库升级；重开必须重建表。
    sqlx::raw_sql("DROP TABLE room_read_state; PRAGMA user_version = 45;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let rebuilt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM room_read_state")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(rebuilt, 0);
    db.close().await;
}

/// v47：收件箱覆盖状态主键、状态 CHECK 与旧库升级。
#[tokio::test]
async fn v47_creates_inbox_state_with_status_check() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inbox-state.db");
    let db = Db::open(&path).await.unwrap();

    let columns: Vec<(String, i64)> = sqlx::query("PRAGMA table_info(inbox_state)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get::<String, _>("name"), row.get::<i64, _>("pk")))
        .collect();
    for column in ["item_key", "status", "snoozed_until", "updated_at"] {
        assert!(
            columns.iter().any(|(name, _)| name == column),
            "v47 应包含 inbox_state.{column}：{columns:?}"
        );
    }
    let primary_key: Vec<(String, i64)> = columns
        .into_iter()
        .filter(|(_, pk)| *pk > 0)
        .collect();
    assert_eq!(primary_key.len(), 1, "主键应为 item_key");
    assert_eq!(primary_key[0].0, "item_key");

    sqlx::query(
        "INSERT INTO inbox_state (item_key, status, snoozed_until, updated_at)
         VALUES ('interaction:1', 'done', NULL, 1)",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let invalid = sqlx::query(
        "INSERT INTO inbox_state (item_key, status, snoozed_until, updated_at)
         VALUES ('bad', 'unknown', NULL, 1)",
    )
    .execute(db.pool())
    .await;
    assert!(invalid.is_err(), "非法 status 必须被 CHECK 拒绝");

    // 回退到 v46 并删表，模拟旧库升级；重开必须重建表。
    sqlx::raw_sql("DROP TABLE inbox_state; PRAGMA user_version = 46;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let rebuilt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM inbox_state")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(rebuilt, 0);
    db.close().await;
}

/// v48：房间归档时间列与旧库升级。
#[tokio::test]
async fn v48_adds_room_archived_at() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("room-archive.db");
    let db = Db::open(&path).await.unwrap();

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(rooms)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        columns.iter().any(|name| name == "archived_at"),
        "v48 应包含 rooms.archived_at：{columns:?}"
    );

    sqlx::query(
        "INSERT INTO rooms (id, name, workspace_dir, created_at)
         VALUES (1, '旧房', '.', 1)",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let archived: Option<i64> = sqlx::query_scalar("SELECT archived_at FROM rooms WHERE id = 1")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(archived, None, "旧房间默认未归档");

    // 回退到 v47 并删列，模拟旧库升级；重开必须恢复列。
    sqlx::raw_sql("ALTER TABLE rooms DROP COLUMN archived_at; PRAGMA user_version = 47;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let archived: Option<i64> = sqlx::query_scalar("SELECT archived_at FROM rooms WHERE id = 1")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(archived, None);
    db.close().await;
}

/// v49：FTS5 表、触发器同步、软删清空与旧库回填。
#[tokio::test]
async fn v49_creates_search_indexes_and_backfills_existing_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("search-fts.db");
    let db = Db::open(&path).await.unwrap();

    let tables: Vec<String> = sqlx::query("SELECT name FROM sqlite_master WHERE type = 'table'")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    for table in ["messages_fts", "tasks_fts", "sessions_fts"] {
        assert!(tables.contains(&table.to_string()), "v49 缺少 {table}");
    }

    sqlx::raw_sql(
        "INSERT INTO agents (id, name, persona, harness, created_at)
         VALUES (1, '检索助手', '人设', 'fake', 1);
         INSERT INTO rooms (id, name, workspace_dir, created_at)
         VALUES (1, '检索房', '.', 1);
         INSERT INTO messages (id, room_id, seq, sender_type, status, content, created_at)
         VALUES (1, 1, 1, 'user', 'final', '部署流程说明', 1);
         INSERT INTO tasks (id, room_id, title, description, status, created_at, updated_at)
         VALUES (1, 1, '发布计划', '灰度与回滚', 'backlog', 1, 1);
         INSERT INTO agent_sessions
           (id, room_id, agent_id, harness, harness_session_id, status, storage_dir, created_at)
         VALUES (1, 1, 1, 'zcode', 'sess_abc', 'active', 'room-1/agent-1/s-1', 1);",
    )
    .execute(db.pool())
    .await
    .unwrap();

    let message_hits: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH '"部署流程"*'"#,
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(message_hits, 1, "消息插入后应立即进入 FTS 索引");

    let task_hits: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM tasks_fts WHERE tasks_fts MATCH '"灰度与回滚"*'"#,
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(task_hits, 1, "任务描述应进入 FTS 索引");

    let session_hits: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM sessions_fts WHERE sessions_fts MATCH '"检索房"*'"#,
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(session_hits, 1, "会话索引应包含房间名");

    // 更新正文：旧词消失、新词出现。
    sqlx::raw_sql("UPDATE messages SET content = '回滚步骤' WHERE id = 1;")
        .execute(db.pool())
        .await
        .unwrap();
    let old_hits: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH '"部署流程"*'"#,
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    let new_hits: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH '"回滚步骤"*'"#,
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(old_hits, 0, "更新正文后旧词必须退出索引");
    assert_eq!(new_hits, 1, "更新正文后新词必须进入索引");

    // 房间改名：会话索引整批重建。
    sqlx::raw_sql("UPDATE rooms SET name = '改名房' WHERE id = 1;")
        .execute(db.pool())
        .await
        .unwrap();
    let old_room_hits: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM sessions_fts WHERE sessions_fts MATCH '"检索房"*'"#,
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    let new_room_hits: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM sessions_fts WHERE sessions_fts MATCH '"改名房"*'"#,
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(old_room_hits, 0, "房间改名后旧名必须退出会话索引");
    assert_eq!(new_room_hits, 1, "房间改名后新名必须进入会话索引");

    // 软删：正文清空后不再命中。
    sqlx::raw_sql(
        "UPDATE messages SET content = '', deleted_at = 1 WHERE id = 1;
         INSERT INTO messages (id, room_id, seq, sender_type, status, content, created_at)
         VALUES (2, 1, 2, 'user', 'final', '历史回填关键词', 2);",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let deleted_hits: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH '"回滚步骤"*'"#,
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(deleted_hits, 0, "软删消息正文清空后不应再命中");

    // 回退到 v48 并删掉 FTS 表与触发器，模拟旧库升级；重开必须重建并回填。
    sqlx::raw_sql(
        "DROP TRIGGER messages_fts_ai;
         DROP TRIGGER messages_fts_ad;
         DROP TRIGGER messages_fts_au;
         DROP TRIGGER tasks_fts_ai;
         DROP TRIGGER tasks_fts_ad;
         DROP TRIGGER tasks_fts_au;
         DROP TRIGGER sessions_fts_ai;
         DROP TRIGGER sessions_fts_ad;
         DROP TRIGGER sessions_fts_au;
         DROP TRIGGER rooms_sessions_fts_au;
         DROP TRIGGER agents_sessions_fts_au;
         DROP TABLE messages_fts;
         DROP TABLE tasks_fts;
         DROP TABLE sessions_fts;
         PRAGMA user_version = 48;",
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let backfilled: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH '"历史回填"*'"#,
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(backfilled, 1, "升级后必须回填旧库消息");
    db.close().await;
}


/// v50：运行活动表、主键、过期索引与运行级联删除。
#[tokio::test]
async fn v50_creates_run_activities_with_cascade() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run-activities.db");
    let db = Db::open(&path).await.unwrap();

    let tables: Vec<String> = sqlx::query("SELECT name FROM sqlite_master WHERE type = 'table'")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        tables.contains(&"run_activities".to_string()),
        "v50 缺少 run_activities：{tables:?}"
    );

    let indexes: Vec<String> =
        sqlx::query("SELECT name FROM sqlite_master WHERE type = 'index'")
            .fetch_all(db.pool())
            .await
            .unwrap()
            .iter()
            .map(|row| row.get::<String, _>("name"))
            .collect();
    assert!(
        indexes
            .iter()
            .any(|name| name == "idx_run_activities_at"),
        "v50 缺少 idx_run_activities_at：{indexes:?}"
    );

    let primary_key: Vec<String> = sqlx::query("PRAGMA table_info(run_activities)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .filter(|row| row.get::<i64, _>("pk") > 0)
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert_eq!(
        primary_key,
        vec!["run_id".to_string(), "seq".to_string()],
        "run_activities 主键必须是 (run_id, seq)"
    );

    sqlx::raw_sql(
        "INSERT INTO agents (id, name, persona, harness, created_at)
         VALUES (1, '活动助手', '人设', 'fake', 1);
         INSERT INTO rooms (id, name, workspace_dir, created_at)
         VALUES (1, '活动房', '.', 1);
         INSERT INTO agent_runs (id, room_id, agent_id, status, prompt, created_at)
         VALUES (1, 1, 1, 'running', '提示', 1);
         INSERT INTO run_activities (run_id, seq, kind, title, detail, at)
         VALUES (1, 1, 'tool', '调用 shell', 'cargo test', 10);",
    )
    .execute(db.pool())
    .await
    .unwrap();

    sqlx::query("DELETE FROM agent_runs WHERE id = 1")
        .execute(db.pool())
        .await
        .unwrap();
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM run_activities")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(remaining, 0, "删除运行必须级联删除活动");

    // 回退到 v49 并删表，模拟旧库升级；重开必须恢复表。
    sqlx::raw_sql(
        "DROP INDEX idx_run_activities_at;
         DROP TABLE run_activities;
         PRAGMA user_version = 49;",
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let restored: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'run_activities'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(restored, 1, "升级后必须重建 run_activities");
    db.close().await;
}

/// v51：消息删除审计表、原文留档索引与消息级联删除。
#[tokio::test]
async fn v51_creates_message_deletions_with_cascade() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("message-deletions.db");
    let db = Db::open(&path).await.unwrap();

    let tables: Vec<String> = sqlx::query("SELECT name FROM sqlite_master WHERE type = 'table'")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        tables.contains(&"message_deletions".to_string()),
        "v51 缺少 message_deletions：{tables:?}"
    );

    let indexes: Vec<String> =
        sqlx::query("SELECT name FROM sqlite_master WHERE type = 'index'")
            .fetch_all(db.pool())
            .await
            .unwrap()
            .iter()
            .map(|row| row.get::<String, _>("name"))
            .collect();
    assert!(
        indexes
            .iter()
            .any(|name| name == "idx_message_deletions_message"),
        "v51 缺少 idx_message_deletions_message：{indexes:?}"
    );

    sqlx::raw_sql(
        "INSERT INTO agents (id, name, persona, harness, created_at)
         VALUES (1, '审计助手', '人设', 'fake', 1);
         INSERT INTO rooms (id, name, workspace_dir, created_at)
         VALUES (1, '审计房', '.', 1);
         INSERT INTO messages (id, room_id, seq, sender_type, status, content, created_at)
         VALUES (1, 1, 1, 'user', 'final', '', 1);
         INSERT INTO message_deletions (message_id, room_id, content, deleted_at)
         VALUES (1, 1, '被删正文', 10);",
    )
    .execute(db.pool())
    .await
    .unwrap();

    sqlx::query("DELETE FROM messages WHERE id = 1")
        .execute(db.pool())
        .await
        .unwrap();
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM message_deletions")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(remaining, 0, "删除消息必须级联删除审计");

    // 回退到 v50 并删表，模拟旧库升级；重开必须恢复表。
    sqlx::raw_sql(
        "DROP INDEX idx_message_deletions_message;
         DROP TABLE message_deletions;
         PRAGMA user_version = 50;",
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let restored: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'message_deletions'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(restored, 1, "升级后必须重建 message_deletions");
    db.close().await;
}

/// v52：会话来源 harness 列；新库默认 NULL，旧库升级可重放。
#[tokio::test]
async fn v52_adds_handover_from_harness_column() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("handover.db");
    let db = Db::open(&path).await.unwrap();

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(agent_sessions)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect();
    assert!(
        columns.contains(&"handover_from_harness".to_string()),
        "v52 缺少 handover_from_harness：{columns:?}"
    );

    sqlx::raw_sql(
        "INSERT INTO agents (id, name, persona, harness, created_at)
         VALUES (1, '交接助手', '人设', 'fake', 1);
         INSERT INTO rooms (id, name, workspace_dir, created_at)
         VALUES (1, '交接房', '.', 1);
         INSERT INTO agent_sessions
           (id, room_id, agent_id, harness, status, storage_dir, created_at,
            last_context_message_id)
         VALUES (1, 1, 1, 'fake', 'active', 'room-1/agent-1/s-1', 1, 0);",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let default_value: Option<String> =
        sqlx::query_scalar("SELECT handover_from_harness FROM agent_sessions WHERE id = 1")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(default_value, None, "未指定来源时该列为 NULL");

    // 回退版本号模拟旧库升级；重开必须保留列与既有数据。
    sqlx::raw_sql("PRAGMA user_version = 51;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let kept: Option<String> =
        sqlx::query_scalar("SELECT handover_from_harness FROM agent_sessions WHERE id = 1")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(kept, None);
    db.close().await;
}

#[tokio::test]
async fn v53_creates_agent_memory_entries_from_v52() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v52-memory.db");

    let db = Db::open(&path).await.unwrap();
    sqlx::raw_sql("DROP TABLE agent_memory_entries; PRAGMA user_version = 52;")
        .execute(db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let table_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master
         WHERE type = 'table' AND name = 'agent_memory_entries'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(table_count, 1);
    let index_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master
         WHERE type = 'index' AND name = 'idx_agent_memory_entries_agent'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(index_count, 1);

    // 外键级联：删除智能体后条目一并删除。
    sqlx::query(
        "INSERT INTO agents (name, persona, harness, created_at)
         VALUES ('级联成员', '人设', 'fake', 0)",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let agent_id: i64 = sqlx::query_scalar("SELECT id FROM agents WHERE name = '级联成员'")
        .fetch_one(db.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO agent_memory_entries (agent_id, content, source, created_at)
         VALUES (?, '条目', 'api', 0)",
    )
    .bind(agent_id)
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::query("DELETE FROM agents WHERE id = ?")
        .bind(agent_id)
        .execute(db.pool())
        .await
        .unwrap();
    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM agent_memory_entries WHERE agent_id = ?")
            .bind(agent_id)
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(remaining, 0, "删除智能体必须级联清理记忆条目");

    // 幂等：版本已推进后再次打开不重复执行迁移。
    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    db.close().await;
}

/// v60：运行活动结构化列；旧行兼容（NULL），回退重跑迁移可补齐。
#[tokio::test]
async fn v60_adds_run_activity_structured_columns() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run-activity-meta.db");
    let db = Db::open(&path).await.unwrap();

    let columns: Vec<(String, String)> = sqlx::query("PRAGMA table_info(run_activities)")
        .fetch_all(db.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get::<String, _>("name"), row.get::<String, _>("type")))
        .collect();
    for (name, kind) in [
        ("tool_call_id", "TEXT"),
        ("tool_name", "TEXT"),
        ("input_json", "TEXT"),
        ("ok", "INTEGER"),
    ] {
        assert!(
            columns
                .iter()
                .any(|(column, ty)| column == name && ty == kind),
            "v60 缺少列 {name} {kind}：{columns:?}"
        );
    }

    sqlx::raw_sql(
        "INSERT INTO agents (id, name, persona, harness, created_at)
         VALUES (1, '活动助手', '人设', 'fake', 1);
         INSERT INTO rooms (id, name, workspace_dir, created_at)
         VALUES (1, '活动房', '.', 1);
         INSERT INTO agent_runs (id, room_id, agent_id, status, prompt, created_at)
         VALUES (1, 1, 1, 'running', '提示', 1);
         INSERT INTO run_activities
           (run_id, seq, kind, title, tool_call_id, tool_name, input_json, ok, at)
         VALUES
           (1, 1, 'tool', '调用 shell', 't1', 'shell', '{\"command\":\"cargo test\"}', NULL, 10),
           (1, 2, 'tool', 'shell 完成', 't1', NULL, NULL, 1, 20);",
    )
    .execute(db.pool())
    .await
    .unwrap();

    // 模拟旧库回退：删列后重放迁移必须补齐列，且旧行仍可读。
    sqlx::raw_sql(
        "ALTER TABLE run_activities DROP COLUMN tool_call_id;
         ALTER TABLE run_activities DROP COLUMN tool_name;
         ALTER TABLE run_activities DROP COLUMN input_json;
         ALTER TABLE run_activities DROP COLUMN ok;
         PRAGMA user_version = 59;",
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    let (tool_call_id, input_json, ok): (Option<String>, Option<String>, Option<i64>) =
        sqlx::query_as(
            "SELECT tool_call_id, input_json, ok FROM run_activities
              WHERE run_id = 1 AND seq = 1",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(tool_call_id, None, "回退后旧行结构化字段必须为 NULL");
    assert_eq!(input_json, None);
    assert_eq!(ok, None);

    // 新结构可写入并按原值读回。
    sqlx::query(
        "INSERT INTO run_activities
           (run_id, seq, kind, title, tool_call_id, tool_name, input_json, ok, at)
         VALUES (1, 3, 'tool', '调用 shell', 't2', 'shell', '{\"command\":\"ls\"}', 0, 30)",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let (tool_call_id, tool_name, input_json, ok): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<i64>,
    ) = sqlx::query_as(
        "SELECT tool_call_id, tool_name, input_json, ok FROM run_activities
          WHERE run_id = 1 AND seq = 3",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(tool_call_id.as_deref(), Some("t2"));
    assert_eq!(tool_name.as_deref(), Some("shell"));
    assert_eq!(input_json.as_deref(), Some("{\"command\":\"ls\"}"));
    assert_eq!(ok, Some(0));

    db.close().await;
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    db.close().await;
}
