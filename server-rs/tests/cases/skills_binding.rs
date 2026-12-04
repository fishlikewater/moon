//! 智能体技能绑定（v38 `agents.skills_json`）的存储与 API 集成测试。


use std::path::Path;

use axum::http::StatusCode;
use crate::common::{get, patch, post, put, setup_with_adapter, TestApp};
use serde_json::{json, Value};

fn write_file(root: &Path, relative: &str, content: &[u8]) -> std::path::PathBuf {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&path, content).unwrap();
    path
}

/// 写入技能并返回 canonical 的 `SKILL.md` 绝对路径。
fn create_skill(workspace: &Path, name: &str, description: &str) -> String {
    let path = write_file(
        workspace,
        &format!(".agents/skills/{name}/SKILL.md"),
        format!("---\nname: {name}\ndescription: \"{description}\"\n---\n# {name}\n").as_bytes(),
    );
    std::fs::canonicalize(&path)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

async fn create_workspace_room(app: &TestApp, workspace: &Path, member_ids: &[i64]) -> i64 {
    let response = post(
        app,
        "/api/rooms",
        json!({
            "name": "技能绑定房间",
            "workspaceDirs": [workspace.to_string_lossy()],
            "memberIds": member_ids,
            "permissionMode": "auto",
        }),
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    response.body["id"].as_i64().unwrap()
}

async fn create_agent_with(app: &TestApp, name: &str, extra: Value) -> crate::common::ApiResponse {
    let mut body = json!({
        "name": name,
        "persona": format!("{name} 的人设"),
        "harness": "fake",
    });
    for (key, value) in extra.as_object().unwrap() {
        body[key] = value.clone();
    }
    post(app, "/api/agents", body).await
}

async fn agent_by_id(app: &TestApp, agent_id: i64) -> Value {
    let response = get(app, "/api/agents").await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["id"].as_i64() == Some(agent_id))
        .cloned()
        .unwrap_or_else(|| panic!("agent {agent_id} missing: {}", response.body))
}

#[tokio::test]
async fn create_normalizes_skills_and_defaults_to_null() {
    let app = setup_with_adapter(None).await;

    let created = create_agent_with(
        &app,
        "绑定成员",
        json!({ "skills": ["alpha", "alpha", " beta "] }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    assert_eq!(created.body["skills"], json!(["alpha", "beta"]));
    let agent_id = created.body["id"].as_i64().unwrap();
    assert_eq!(
        agent_by_id(&app, agent_id).await["skills"],
        json!(["alpha", "beta"]),
        "列表响应必须返回归一化后的绑定"
    );

    let plain = create_agent_with(&app, "未绑定成员", json!({})).await;
    assert_eq!(plain.status, StatusCode::CREATED, "{:?}", plain.body);
    assert_eq!(plain.body["skills"], Value::Null, "缺省绑定应为 null（全部技能）");
}

#[tokio::test]
async fn patch_skills_keeps_three_state_semantics() {
    let app = setup_with_adapter(None).await;
    let created = create_agent_with(&app, "三态成员", json!({ "skills": ["alpha"] })).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let agent_id = created.body["id"].as_i64().unwrap();
    let uri = format!("/api/agents/{agent_id}");

    let empty = patch(&app, &uri, json!({ "skills": [] })).await;
    assert_eq!(empty.status, StatusCode::OK, "{:?}", empty.body);
    assert_eq!(empty.body["skills"], json!([]), "[] 表示不注入");

    let cleared = patch(&app, &uri, json!({ "skills": null })).await;
    assert_eq!(cleared.status, StatusCode::OK, "{:?}", cleared.body);
    assert_eq!(cleared.body["skills"], Value::Null, "null 表示全部技能");

    let reset = patch(&app, &uri, json!({ "skills": ["beta"] })).await;
    assert_eq!(reset.status, StatusCode::OK, "{:?}", reset.body);
    assert_eq!(reset.body["skills"], json!(["beta"]));

    let kept = patch(&app, &uri, json!({ "persona": "新的人设" })).await;
    assert_eq!(kept.status, StatusCode::OK, "{:?}", kept.body);
    assert_eq!(kept.body["persona"], "新的人设");
    assert_eq!(kept.body["skills"], json!(["beta"]), "未传 skills 时保持原值");
}

#[tokio::test]
async fn invalid_skills_are_rejected_without_mutating_binding() {
    let app = setup_with_adapter(None).await;
    let created = create_agent_with(&app, "非法绑定成员", json!({ "skills": ["alpha"] })).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let agent_id = created.body["id"].as_i64().unwrap();

    let too_many: Vec<String> = (0..21).map(|index| format!("skill-{index}")).collect();
    let cases = [
        json!({ "skills": "alpha" }),
        json!({ "skills": ["alpha", 1] }),
        json!({ "skills": [""] }),
        json!({ "skills": ["  "] }),
        json!({ "skills": too_many }),
        json!({ "skills": ["a/b"] }),
        json!({ "skills": { "alpha": true } }),
    ];

    for (index, body) in cases.iter().enumerate() {
        let response = patch(&app, &format!("/api/agents/{agent_id}"), body.clone()).await;
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "PATCH {body} 应被拒绝：{:?}",
            response.body
        );
        assert_eq!(response.body["error"]["code"], "VALIDATION_FAILED", "{body}");
        assert_eq!(
            agent_by_id(&app, agent_id).await["skills"],
            json!(["alpha"]),
            "非法 PATCH {body} 不得改变原绑定"
        );

        let create = create_agent_with(&app, &format!("非法创建{index}"), body.clone()).await;
        assert_eq!(
            create.status,
            StatusCode::BAD_REQUEST,
            "POST {body} 应被拒绝：{:?}",
            create.body
        );
        assert_eq!(create.body["error"]["code"], "VALIDATION_FAILED", "{body}");
    }
}

#[tokio::test]
async fn agent_skills_endpoint_filters_room_skills_by_binding() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("binding-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    create_skill(&workspace, "alpha", "Alpha desc");
    let beta_path = create_skill(&workspace, "beta", "Beta desc");

    let bound = create_agent_with(
        &app,
        "索引成员",
        json!({ "skills": ["beta", "missing"] }),
    )
    .await;
    assert_eq!(bound.status, StatusCode::CREATED, "{:?}", bound.body);
    let agent_id = bound.body["id"].as_i64().unwrap();
    let room_id = create_workspace_room(&app, &workspace, &[agent_id]).await;

    let response = get(&app, &format!("/api/agents/{agent_id}/skills?roomId={room_id}")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["agentId"], agent_id);
    assert_eq!(response.body["roomId"], room_id);
    assert_eq!(response.body["binding"], json!(["beta", "missing"]));
    let skills = response.body["skills"]["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 1, "只应返回绑定命中的技能：{skills:?}");
    assert_eq!(skills[0]["name"], "beta");
    assert_eq!(skills[0]["path"], beta_path);
    assert_eq!(response.body["skills"]["total"], 1, "total 为过滤后数量");
    assert_eq!(response.body["skills"]["truncated"], false);
    let expected_index = format!("- beta: Beta desc ({beta_path})\n");
    assert_eq!(
        response.body["skills"]["indexChars"],
        expected_index.chars().count()
    );

    // null 绑定（全部）返回两条；[] 绑定不返回任何技能。
    let all = create_agent_with(&app, "全量成员", json!({})).await;
    let all_id = all.body["id"].as_i64().unwrap();
    let all_response = get(&app, &format!("/api/agents/{all_id}/skills?roomId={room_id}")).await;
    assert_eq!(all_response.status, StatusCode::OK, "{:?}", all_response.body);
    assert_eq!(all_response.body["binding"], Value::Null);
    assert_eq!(all_response.body["skills"]["total"], 2);

    let none = create_agent_with(&app, "空绑定成员", json!({ "skills": [] })).await;
    let none_id = none.body["id"].as_i64().unwrap();
    let none_response = get(&app, &format!("/api/agents/{none_id}/skills?roomId={room_id}")).await;
    assert_eq!(none_response.status, StatusCode::OK, "{:?}", none_response.body);
    assert_eq!(none_response.body["binding"], json!([]));
    assert_eq!(none_response.body["skills"]["skills"], json!([]));
    assert_eq!(none_response.body["skills"]["total"], 0);
    assert_eq!(none_response.body["skills"]["indexChars"], 0);

    let missing_room = get(&app, &format!("/api/agents/{agent_id}/skills")).await;
    assert_eq!(missing_room.status, StatusCode::BAD_REQUEST, "{:?}", missing_room.body);
    assert_eq!(missing_room.body["error"]["code"], "VALIDATION_FAILED");
    assert_eq!(missing_room.body["error"]["message"], "缺少 roomId");

    let unknown_room = get(&app, &format!("/api/agents/{agent_id}/skills?roomId=99999")).await;
    assert_eq!(unknown_room.status, StatusCode::NOT_FOUND, "{:?}", unknown_room.body);

    let unknown_agent = get(&app, &format!("/api/agents/99999/skills?roomId={room_id}")).await;
    assert_eq!(unknown_agent.status, StatusCode::NOT_FOUND, "{:?}", unknown_agent.body);
}

#[tokio::test]
async fn binding_filters_before_twenty_item_truncation() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("binding-truncation-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    // 21 个技能；绑定排序末位（第 21 个）的技能，若过滤发生在 20 条截断之后，
    // 该技能已被丢弃，接口会返回空列表。
    for index in 0..21 {
        create_skill(&workspace, &format!("skill-{index:02}"), "desc");
    }
    let bound = create_agent_with(&app, "截断成员", json!({ "skills": ["skill-20"] })).await;
    assert_eq!(bound.status, StatusCode::CREATED, "{:?}", bound.body);
    let agent_id = bound.body["id"].as_i64().unwrap();
    let room_id = create_workspace_room(&app, &workspace, &[agent_id]).await;

    let response = get(&app, &format!("/api/agents/{agent_id}/skills?roomId={room_id}")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    let names: Vec<&str> = response.body["skills"]["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|skill| skill["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["skill-20"], "绑定必须在 20 条截断之前过滤");
    assert_eq!(response.body["skills"]["total"], 1);
    assert_eq!(response.body["skills"]["truncated"], false);
}

#[tokio::test]
async fn put_skills_updates_agent_and_rejects_builtin() {
    let app = setup_with_adapter(None).await;
    let created = create_agent_with(&app, "专用接口成员", json!({})).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let agent_id = created.body["id"].as_i64().unwrap();
    let uri = format!("/api/agents/{agent_id}/skills");

    let updated = put(
        &app,
        &uri,
        json!({ "skills": ["beta", "beta", " alpha "] }),
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK, "{:?}", updated.body);
    assert_eq!(updated.body["id"], agent_id);
    assert_eq!(updated.body["skills"], json!(["beta", "alpha"]));
    assert_eq!(agent_by_id(&app, agent_id).await["skills"], json!(["beta", "alpha"]));

    let cleared = put(&app, &uri, json!({ "skills": null })).await;
    assert_eq!(cleared.status, StatusCode::OK, "{:?}", cleared.body);
    assert_eq!(cleared.body["skills"], Value::Null);

    let missing = put(&app, &uri, json!({ "anything": true })).await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST, "{:?}", missing.body);
    assert_eq!(missing.body["error"]["code"], "VALIDATION_FAILED");
    assert_eq!(missing.body["error"]["message"], "缺少 skills");

    let unknown = put(&app, "/api/agents/99999/skills", json!({ "skills": [] })).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{:?}", unknown.body);

    let builtin_id = crate::common::builtin_moderator_id(&app).await;
    let builtin_put = put(
        &app,
        &format!("/api/agents/{builtin_id}/skills"),
        json!({ "skills": [] }),
    )
    .await;
    assert_eq!(builtin_put.status, StatusCode::CONFLICT, "{:?}", builtin_put.body);
    assert_eq!(builtin_put.body["error"]["code"], "CONSTRAINT_VIOLATION");

    let builtin_patch = patch(
        &app,
        &format!("/api/agents/{builtin_id}"),
        json!({ "skills": [] }),
    )
    .await;
    assert_eq!(builtin_patch.status, StatusCode::CONFLICT, "{:?}", builtin_patch.body);
    assert_eq!(builtin_patch.body["error"]["code"], "CONSTRAINT_VIOLATION");
    assert_eq!(
        agent_by_id(&app, builtin_id).await["skills"],
        Value::Null,
        "内置主持人始终为全部技能"
    );
}
