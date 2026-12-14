//! 应用设置 API 集成测试。

use axum::http::StatusCode;
use moon_server::db::Db;
use moon_server::{build_app, AppState, AppStateOptions};
use serde_json::{json, Value};


use crate::common::*;

#[tokio::test]
async fn settings_defaults_and_runtime_shape() {
    let app = setup().await;
    let response = get(&app, "/api/settings").await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    let settings = &response.body["settings"];
    assert_eq!(settings["defaultRoomPermissionMode"], "auto");
    assert_eq!(settings["defaultRoomDiscussionRounds"], 5);
    assert_eq!(settings["contextCompressionEnabled"], true);
    assert_eq!(settings["contextBudgetChars"], 24_000);
    assert_eq!(settings["attachmentMaxFileBytes"], 26_214_400);
    assert_eq!(settings["attachmentMaxFilesPerMessage"], 10);
    assert_eq!(settings["remoteAccessEnabled"], false);
    assert_eq!(settings["remoteAccessPort"], 8_443);
    assert_eq!(settings["autoResumeTasks"], true);
    assert_eq!(
        settings["runTimeoutSecs"], 1800,
        "运行时长默认 1800 秒（环境变量未设置时）：{:?}",
        response.body
    );
}

#[tokio::test]
async fn notification_settings_default_and_roundtrip() {
    let app = setup().await;
    let keys = [
        "notifyRunFinished",
        "notifyRunFailed",
        "notifyNeedsYou",
        "notifyDesktopEnabled",
    ];
    let defaults = get(&app, "/api/settings").await;
    for key in keys {
        assert_eq!(defaults.body["settings"][key], true, "{key}");
    }

    let patched = patch(
        &app,
        "/api/settings",
        json!({
            "notifyRunFinished": false,
            "notifyRunFailed": false,
            "notifyNeedsYou": false,
            "notifyDesktopEnabled": false,
        }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK, "{:?}", patched.body);
    for key in keys {
        assert_eq!(patched.body[key], false, "{key}");
    }

    let fetched = get(&app, "/api/settings").await;
    for key in keys {
        assert_eq!(fetched.body["settings"][key], false, "{key}");
    }
}

#[tokio::test]
async fn auto_resume_tasks_setting_roundtrip() {
    let app = setup().await;
    let patched = patch(&app, "/api/settings", json!({ "autoResumeTasks": false })).await;
    assert_eq!(patched.status, StatusCode::OK, "{:?}", patched.body);
    assert_eq!(patched.body["autoResumeTasks"], false);
    let fetched = get(&app, "/api/settings").await;
    assert_eq!(fetched.body["settings"]["autoResumeTasks"], false);

    let rejected = patch(&app, "/api/settings", json!({ "autoResumeTasks": "yes" })).await;
    assert_eq!(rejected.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn run_timeout_secs_accepts_zero_and_valid_range() {
    let app = setup().await;

    for value in [0_i64, 60, 86_400] {
        let patched = patch(&app, "/api/settings", json!({ "runTimeoutSecs": value })).await;
        assert_eq!(patched.status, StatusCode::OK, "{:?}", patched.body);
        assert_eq!(patched.body["runTimeoutSecs"], value);
        let fetched = get(&app, "/api/settings").await;
        assert_eq!(fetched.body["settings"]["runTimeoutSecs"], value);
    }

    for value in [59_i64, 86_401] {
        let rejected = patch(&app, "/api/settings", json!({ "runTimeoutSecs": value })).await;
        assert_eq!(rejected.status, StatusCode::BAD_REQUEST, "{:?}", rejected.body);
    }
    let not_number = patch(&app, "/api/settings", json!({ "runTimeoutSecs": "abc" })).await;
    assert_eq!(not_number.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn context_budget_upper_limit_is_one_million() {
    let app = setup().await;

    let patched = patch(
        &app,
        "/api/settings",
        json!({ "contextBudgetChars": 1_000_000 }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK, "{:?}", patched.body);
    assert_eq!(patched.body["contextBudgetChars"], 1_000_000);
    let fetched = get(&app, "/api/settings").await;
    assert_eq!(fetched.body["settings"]["contextBudgetChars"], 1_000_000);

    let rejected = patch(
        &app,
        "/api/settings",
        json!({ "contextBudgetChars": 1_000_001 }),
    )
    .await;
    assert_eq!(
        rejected.status, StatusCode::BAD_REQUEST,
        "{:?}",
        rejected.body
    );
}

#[tokio::test]
async fn partial_patch_updates_only_given_keys_and_persists_after_reopen() {
    let app = setup().await;
    let patched = patch(
        &app,
        "/api/settings",
        json!({
            "defaultRoomPermissionMode": "plan",
            "contextBudgetChars": 8000,
        }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK, "{:?}", patched.body);
    assert_eq!(patched.body["defaultRoomPermissionMode"], "plan");
    assert_eq!(patched.body["contextBudgetChars"], 8000);
    assert_eq!(patched.body["defaultRoomDiscussionRounds"], 5);

    let again = get(&app, "/api/settings").await;
    assert_eq!(again.body["settings"]["defaultRoomPermissionMode"], "plan");
    assert_eq!(again.body["settings"]["contextBudgetChars"], 8000);

    // 用同一数据库文件重新装配 AppState，验证设置不是进程内状态。
    let db_path = app.dir.path().join("moon.db");
    let db = Db::open(&db_path).await.unwrap();
    let reopened = AppState::new_with_options(
        db,
        app.dir.path().join("sessions-2"),
        AppStateOptions::default(),
    )
    .await
    .unwrap();
    let router = build_app(reopened);
    let request = axum::http::Request::builder()
        .method(axum::http::Method::GET)
        .uri("/api/settings")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = tower::ServiceExt::oneshot(router, request).await.unwrap();
    let bytes = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap()
        .to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["settings"]["defaultRoomPermissionMode"], "plan");
    assert_eq!(body["settings"]["contextBudgetChars"], 8000);
}

#[tokio::test]
async fn invalid_patch_is_rejected_atomically() {
    let app = setup().await;
    let before = get(&app, "/api/settings").await;

    for payload in [
        json!({"defaultRoomPermissionMode": "nope"}),
        json!({"defaultRoomDiscussionRounds": 0}),
        json!({"defaultRoomDiscussionRounds": 51}),
        json!({"contextBudgetChars": 1999}),
        json!({"attachmentMaxFileBytes": 1024}),
        json!({"attachmentMaxFilesPerMessage": 21}),
        json!({"contextCompressionEnabled": "yes"}),
        json!({"unknownKey": 1}),
        json!({"defaultRoomDiscussionRounds": 8, "contextBudgetChars": 1}),
    ] {
        let response = patch(&app, "/api/settings", payload.clone()).await;
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "应拒绝 {payload}: {:?}",
            response.body
        );
    }

    let after = get(&app, "/api/settings").await;
    assert_eq!(
        before.body["settings"], after.body["settings"],
        "非法 PATCH 不能产生部分写入"
    );
}

#[tokio::test]
async fn remote_access_settings_validate_port_range() {
    let app = setup().await;
    let patched = patch(
        &app,
        "/api/settings",
        json!({ "remoteAccessEnabled": true, "remoteAccessPort": 9_443 }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK, "{:?}", patched.body);
    assert_eq!(patched.body["remoteAccessEnabled"], true);
    assert_eq!(patched.body["remoteAccessPort"], 9_443);

    for value in [1_023_i64, 65_536] {
        let rejected = patch(
            &app,
            "/api/settings",
            json!({ "remoteAccessPort": value }),
        )
        .await;
        assert_eq!(
            rejected.status,
            StatusCode::BAD_REQUEST,
            "端口 {value} 应被拒绝：{:?}",
            rejected.body
        );
    }
    let not_bool = patch(&app, "/api/settings", json!({ "remoteAccessEnabled": "yes" })).await;
    assert_eq!(not_bool.status, StatusCode::BAD_REQUEST);

    let fetched = get(&app, "/api/settings").await;
    assert_eq!(fetched.body["settings"]["remoteAccessEnabled"], true);
    assert_eq!(fetched.body["settings"]["remoteAccessPort"], 9_443);
}

#[tokio::test]
async fn settings_reject_non_object_body() {
    let app = setup().await;
    let response = patch(&app, "/api/settings", json!([1, 2, 3])).await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST, "{:?}", response.body);
}

#[tokio::test]
async fn suggestion_settings_require_enabled_provider_and_listed_model() {
    let app = setup().await;
    let created = post(
        &app,
        "/api/api-providers",
        json!({
            "name": "建议供应商",
            "protocol": "openai",
            "baseUrl": "http://127.0.0.1:9/v1",
            "apiKey": "",
            "enabled": true,
            "models": [{ "id": "suggest-model", "name": "Suggest" }],
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let provider_id = created.body["id"].as_i64().expect("provider id");

    // 开启但缺供应商、缺模型、供应商不存在、模型不在列表，全部 400。
    for payload in [
        json!({ "suggestNextPromptEnabled": true }),
        json!({
            "suggestNextPromptEnabled": true,
            "suggestNextPromptProviderId": provider_id,
            "suggestNextPromptModelId": "  ",
        }),
        json!({
            "suggestNextPromptEnabled": true,
            "suggestNextPromptProviderId": 9_999,
            "suggestNextPromptModelId": "suggest-model",
        }),
        json!({
            "suggestNextPromptEnabled": true,
            "suggestNextPromptProviderId": provider_id,
            "suggestNextPromptModelId": "not-in-list",
        }),
    ] {
        let rejected = patch(&app, "/api/settings", payload.clone()).await;
        assert_eq!(
            rejected.status,
            StatusCode::BAD_REQUEST,
            "应拒绝 {payload}: {:?}",
            rejected.body
        );
    }

    // 合法组合保存后回读一致。
    let saved = patch(
        &app,
        "/api/settings",
        json!({
            "suggestNextPromptEnabled": true,
            "suggestNextPromptProviderId": provider_id,
            "suggestNextPromptModelId": "suggest-model",
        }),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);
    let fetched = get(&app, "/api/settings").await;
    let settings = &fetched.body["settings"];
    assert_eq!(settings["suggestNextPromptEnabled"], true);
    assert_eq!(settings["suggestNextPromptProviderId"], provider_id);
    assert_eq!(settings["suggestNextPromptModelId"], "suggest-model");

    // 停用的供应商不能作为建议模型来源：先关掉再尝试开启，校验才会生效。
    let disabled = patch(
        &app,
        &format!("/api/api-providers/{provider_id}"),
        json!({ "enabled": false }),
    )
    .await;
    assert_eq!(disabled.status, StatusCode::OK, "{:?}", disabled.body);
    let off = patch(
        &app,
        "/api/settings",
        json!({ "suggestNextPromptEnabled": false, "suggestNextPromptModelId": "" }),
    )
    .await;
    assert_eq!(off.status, StatusCode::OK, "{:?}", off.body);
    let rejected = patch(
        &app,
        "/api/settings",
        json!({
            "suggestNextPromptEnabled": true,
            "suggestNextPromptProviderId": provider_id,
            "suggestNextPromptModelId": "suggest-model",
        }),
    )
    .await;
    assert_eq!(rejected.status, StatusCode::BAD_REQUEST, "{:?}", rejected.body);
}

#[tokio::test]
async fn suggestion_settings_dangling_provider_does_not_block_other_saves() {
    let app = setup().await;
    let created = post(
        &app,
        "/api/api-providers",
        json!({
            "name": "临时建议供应商",
            "protocol": "openai",
            "baseUrl": "http://127.0.0.1:9/v1",
            "apiKey": "",
            "enabled": true,
            "models": [{ "id": "suggest-model", "name": "Suggest" }],
        }),
    )
    .await;
    let provider_id = created.body["id"].as_i64().expect("provider id");
    let saved = patch(
        &app,
        "/api/settings",
        json!({
            "suggestNextPromptEnabled": true,
            "suggestNextPromptProviderId": provider_id,
            "suggestNextPromptModelId": "suggest-model",
        }),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);

    let deleted = delete(&app, &format!("/api/api-providers/{provider_id}")).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);

    // 供应商被删后，修改无关设置仍应成功；开启状态的旧值不被“顺手”校验拦住。
    let unrelated = patch(&app, "/api/settings", json!({ "contextBudgetChars": 9_000 })).await;
    assert_eq!(unrelated.status, StatusCode::OK, "{:?}", unrelated.body);
    assert_eq!(unrelated.body["contextBudgetChars"], 9_000);

    // 设置页每次提交整个设置对象：用回读到的完整设置再提交一次也不能被拦。
    let full = get(&app, "/api/settings").await;
    let mut full_patch = full.body["settings"].clone();
    full_patch["contextBudgetChars"] = json!(9_500);
    let resaved = patch(&app, "/api/settings", full_patch).await;
    assert_eq!(resaved.status, StatusCode::OK, "{:?}", resaved.body);
    assert_eq!(resaved.body["contextBudgetChars"], 9_500);

    // 建议配置真的变化时校验生效：改到不存在的供应商 → 400；关掉开关 → 200。
    let rejected = patch(
        &app,
        "/api/settings",
        json!({
            "suggestNextPromptEnabled": true,
            "suggestNextPromptProviderId": 9_999,
            "suggestNextPromptModelId": "suggest-model",
        }),
    )
    .await;
    assert_eq!(rejected.status, StatusCode::BAD_REQUEST, "{:?}", rejected.body);
    let disabled = patch(&app, "/api/settings", json!({ "suggestNextPromptEnabled": false })).await;
    assert_eq!(disabled.status, StatusCode::OK, "{:?}", disabled.body);
    assert_eq!(disabled.body["suggestNextPromptEnabled"], false);
}
