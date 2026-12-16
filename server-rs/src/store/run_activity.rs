//! 运行活动访问层。
//!
//! 活动在运行期间、广播前写入；读取按 `seq` 升序。单次运行超过保留上限时，
//! 写入事务内同步裁剪最旧条目；保留期清理由 service 层调度。

use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

use crate::db::Db;
use crate::domain::run::{RunActivity, RunActivityKind};
use crate::error::{AppError, AppResult};

const ACTIVITY_COLUMNS: &str =
    "run_id, seq, kind, title, detail, tool_call_id, tool_name, input_json, ok, at";

#[derive(Debug, Clone)]
pub struct RunActivityStore {
    db: Db,
}

impl RunActivityStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// 追加一条活动；`(run_id, seq)` 冲突时覆盖，随后裁剪超出 `keep` 的旧条目。
    pub async fn append(&self, activity: &RunActivity, keep: i64) -> AppResult<()> {
        let mut tx = self.pool().begin().await?;
        sqlx::query(
            "INSERT INTO run_activities
               (run_id, seq, kind, title, detail, tool_call_id, tool_name, input_json, ok, at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(run_id, seq) DO UPDATE SET
               kind = excluded.kind,
               title = excluded.title,
               detail = excluded.detail,
               tool_call_id = excluded.tool_call_id,
               tool_name = excluded.tool_name,
               input_json = excluded.input_json,
               ok = excluded.ok,
               at = excluded.at",
        )
        .bind(activity.run_id)
        .bind(activity.seq)
        .bind(activity.kind.as_str())
        .bind(&activity.title)
        .bind(&activity.detail)
        .bind(&activity.tool_call_id)
        .bind(&activity.tool_name)
        .bind(&activity.input)
        .bind(activity.ok)
        .bind(activity.at)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "DELETE FROM run_activities
              WHERE run_id = ?
                AND seq <= (
                  SELECT COALESCE(MAX(seq), 0) - ? FROM run_activities WHERE run_id = ?
                )",
        )
        .bind(activity.run_id)
        .bind(keep)
        .bind(activity.run_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// 按 `seq` 升序返回某次运行的活动。
    pub async fn list(&self, run_id: i64) -> AppResult<Vec<RunActivity>> {
        let rows = sqlx::query(&format!(
            "SELECT {ACTIVITY_COLUMNS} FROM run_activities WHERE run_id = ? ORDER BY seq"
        ))
        .bind(run_id)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_activity_row).collect()
    }

    /// 当前房间主线可见消息关联的运行 id，按 id 升序。
    ///
    /// 作用域与 `MessageStore::list_by_room` 一致：只含主线消息且位于历史水位之后。
    pub async fn list_room_run_ids(&self, room_id: i64) -> AppResult<Vec<i64>> {
        let rows = sqlx::query(
            "SELECT DISTINCT run_id FROM messages
              WHERE room_id = ?
                AND thread_root_id IS NULL
                AND run_id IS NOT NULL
                AND id > COALESCE(
                      (SELECT history_start_message_id FROM rooms WHERE id = ?), 0)
              ORDER BY run_id",
        )
        .bind(room_id)
        .bind(room_id)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter()
            .map(|row| row.try_get("run_id").map_err(AppError::from))
            .collect()
    }

    /// 当前房间主线可见消息关联运行的活动，按 `run_id, seq` 升序。
    ///
    /// 作用域与 `MessageStore::list_by_room` 一致：只含主线消息且位于历史水位之后。
    pub async fn list_by_room(&self, room_id: i64) -> AppResult<Vec<RunActivity>> {
        let rows = sqlx::query(&format!(
            "SELECT {ACTIVITY_COLUMNS} FROM run_activities
              WHERE run_id IN (
                SELECT DISTINCT run_id FROM messages
                 WHERE room_id = ?
                   AND thread_root_id IS NULL
                   AND run_id IS NOT NULL
                   AND id > COALESCE(
                         (SELECT history_start_message_id FROM rooms WHERE id = ?), 0)
              )
              ORDER BY run_id, seq"
        ))
        .bind(room_id)
        .bind(room_id)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_activity_row).collect()
    }

    /// 删除早于 `cutoff` 的活动，返回删除行数。
    pub async fn prune_before(&self, cutoff: i64) -> AppResult<u64> {
        let result = sqlx::query("DELETE FROM run_activities WHERE at < ?")
            .bind(cutoff)
            .execute(self.pool())
            .await?;
        Ok(result.rows_affected())
    }
}

fn map_activity_row(row: SqliteRow) -> AppResult<RunActivity> {
    let kind_raw: String = row.try_get("kind")?;
    let kind = RunActivityKind::parse(&kind_raw)
        .ok_or_else(|| AppError::internal(format!("run_activities.kind 非法：{kind_raw}")))?;
    Ok(RunActivity {
        run_id: row.try_get("run_id")?,
        seq: row.try_get("seq")?,
        kind,
        title: row.try_get("title")?,
        detail: row.try_get("detail")?,
        tool_call_id: row.try_get("tool_call_id")?,
        tool_name: row.try_get("tool_name")?,
        input: row.try_get("input_json")?,
        ok: row.try_get::<Option<bool>, _>("ok")?,
        at: row.try_get("at")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn store_with_run() -> (RunActivityStore, Db) {
        let db = Db::open_in_memory().await.expect("in-memory db");
        sqlx::raw_sql(
            "INSERT INTO agents (id, name, persona, harness, created_at)
             VALUES (1, '成员', '人设', 'fake', 1);
             INSERT INTO rooms (id, name, workspace_dir, created_at)
             VALUES (1, '活动房', 'E:/tmp/run-activity', 1);
             INSERT INTO agent_runs (id, room_id, agent_id, status, prompt, created_at)
             VALUES (1, 1, 1, 'running', '提示', 1);",
        )
        .execute(db.pool())
        .await
        .expect("fixture");
        (RunActivityStore::new(db.clone()), db)
    }

    fn activity(seq: i64, at: i64) -> RunActivity {
        RunActivity {
            run_id: 1,
            seq,
            kind: RunActivityKind::Tool,
            title: format!("活动 {seq}"),
            detail: Some(format!("明细 {seq}")),
            tool_call_id: None,
            tool_name: None,
            input: None,
            ok: None,
            at,
        }
    }

    #[tokio::test]
    async fn append_lists_in_seq_order_and_upserts_same_seq() {
        let (store, _db) = store_with_run().await;
        store.append(&activity(2, 20), 300).await.expect("append 2");
        store.append(&activity(1, 10), 300).await.expect("append 1");
        let mut updated = activity(2, 25);
        updated.title = "覆盖后的活动".to_string();
        store.append(&updated, 300).await.expect("upsert 2");

        let listed = store.list(1).await.expect("list");
        assert_eq!(listed.iter().map(|item| item.seq).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(listed[1].title, "覆盖后的活动");
        assert_eq!(listed[1].at, 25);
    }

    #[tokio::test]
    async fn append_roundtrips_tool_meta() {
        let (store, _db) = store_with_run().await;
        let mut start = activity(1, 10);
        start.tool_call_id = Some("t1".to_string());
        start.tool_name = Some("shell".to_string());
        start.input = Some("{\"command\":\"cargo test\"}".to_string());
        store.append(&start, 300).await.expect("append start");

        let mut end = activity(2, 20);
        end.title = "shell 失败".to_string();
        end.tool_call_id = Some("t1".to_string());
        end.ok = Some(false);
        store.append(&end, 300).await.expect("append end");

        let listed = store.list(1).await.expect("list");
        assert_eq!(listed[0].tool_call_id.as_deref(), Some("t1"));
        assert_eq!(listed[0].tool_name.as_deref(), Some("shell"));
        assert_eq!(
            listed[0].input.as_deref(),
            Some("{\"command\":\"cargo test\"}")
        );
        assert_eq!(listed[0].ok, None);
        assert_eq!(listed[1].tool_call_id.as_deref(), Some("t1"));
        assert_eq!(listed[1].ok, Some(false));
        assert_eq!(listed[1].input, None);
    }

    #[tokio::test]
    async fn list_by_room_uses_mainline_history_scope() {
        let db = Db::open_in_memory().await.expect("in-memory db");
        sqlx::raw_sql(
            "INSERT INTO agents (id, name, persona, harness, created_at)
             VALUES (1, '成员', '人设', 'fake', 1);
             INSERT INTO rooms (id, name, workspace_dir, created_at, history_start_message_id)
             VALUES (1, '活动房', 'E:/tmp/room-1', 1, 10),
                    (2, '别处', 'E:/tmp/room-2', 1, 0);
             INSERT INTO agent_runs (id, room_id, agent_id, status, prompt, created_at)
             VALUES (1, 1, 1, 'succeeded', '主线当前', 1),
                    (2, 1, 1, 'succeeded', '历史水位前', 1),
                    (3, 1, 1, 'succeeded', '线程回复', 1),
                    (4, 2, 1, 'succeeded', '其它房间', 1);
             INSERT INTO messages
               (id, room_id, seq, sender_type, sender_agent_id, status, content, run_id, thread_root_id, created_at)
             VALUES (11, 1, 1, 'agent', 1, 'final', '当前主线', 1, NULL, 1),
                    (9, 1, 2, 'agent', 1, 'final', '水位前', 2, NULL, 1),
                    (13, 1, 3, 'agent', 1, 'final', '线程回复', 3, 11, 1),
                    (14, 2, 1, 'agent', 1, 'final', '其他房间', 4, NULL, 1);
             INSERT INTO run_activities (run_id, seq, kind, title, detail, at)
             VALUES (1, 2, 'tool', '主二', NULL, 2),
                    (1, 1, 'tool', '主一', NULL, 1),
                    (2, 1, 'tool', '旧一', NULL, 1),
                    (3, 1, 'tool', '线程一', NULL, 1),
                    (4, 1, 'tool', '别处一', NULL, 1);",
        )
        .execute(db.pool())
        .await
        .expect("fixture");
        let store = RunActivityStore::new(db);

        let room_one = store.list_by_room(1).await.expect("room one");
        assert_eq!(
            store.list_room_run_ids(1).await.expect("room one ids"),
            vec![1]
        );
        assert_eq!(
            room_one
                .iter()
                .map(|item| (item.run_id, item.seq))
                .collect::<Vec<_>>(),
            vec![(1, 1), (1, 2)],
            "只返回当前水位后的主线运行，且按 run_id、seq 升序"
        );
        let room_two = store.list_by_room(2).await.expect("room two");
        assert_eq!(
            store.list_room_run_ids(2).await.expect("room two ids"),
            vec![4]
        );
        assert_eq!(
            room_two
                .iter()
                .map(|item| (item.run_id, item.seq))
                .collect::<Vec<_>>(),
            vec![(4, 1)],
            "房间之间互不串数据"
        );
    }

    #[tokio::test]
    async fn append_trims_oldest_beyond_limit() {
        let (store, _db) = store_with_run().await;
        for seq in 1..=5 {
            store.append(&activity(seq, seq * 10), 3).await.expect("append");
        }

        let listed = store.list(1).await.expect("list");
        assert_eq!(
            listed.iter().map(|item| item.seq).collect::<Vec<_>>(),
            vec![3, 4, 5],
            "超过上限时丢弃最旧条目"
        );
    }

    #[tokio::test]
    async fn prune_before_removes_only_expired() {
        let (store, _db) = store_with_run().await;
        store.append(&activity(1, 100), 300).await.expect("append old");
        store.append(&activity(2, 200), 300).await.expect("append new");

        let deleted = store.prune_before(150).await.expect("prune");
        assert_eq!(deleted, 1);

        let listed = store.list(1).await.expect("list");
        assert_eq!(listed.iter().map(|item| item.seq).collect::<Vec<_>>(), vec![2]);
    }

    #[tokio::test]
    async fn deleting_run_cascades_activities() {
        let (store, db) = store_with_run().await;
        store.append(&activity(1, 100), 300).await.expect("append");

        sqlx::query("DELETE FROM agent_runs WHERE id = 1")
            .execute(db.pool())
            .await
            .expect("delete run");

        assert!(store.list(1).await.expect("list").is_empty());
    }

    #[tokio::test]
    async fn deleting_room_cascades_activities() {
        let (store, db) = store_with_run().await;
        store.append(&activity(1, 100), 300).await.expect("append");

        let rooms = crate::store::RoomStore::new(db.clone());
        assert!(rooms.delete(1).await.expect("delete room"));

        assert!(store.list(1).await.expect("list").is_empty());
    }

    #[tokio::test]
    async fn invalid_kind_is_internal_error() {
        let (store, db) = store_with_run().await;
        sqlx::query(
            "INSERT INTO run_activities (run_id, seq, kind, title, detail, at)
             VALUES (1, 1, 'bogus', '非法类型', NULL, 1)",
        )
        .execute(db.pool())
        .await
        .expect("raw insert");

        let error = store.list(1).await.expect_err("invalid kind must fail");
        assert!(
            error.message.contains("run_activities.kind"),
            "unexpected error: {}",
            error.message
        );
    }
}
