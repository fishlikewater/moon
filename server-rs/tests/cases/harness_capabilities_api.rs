//! `GET /api/harnesses/capabilities` 集成测试。

use axum::http::StatusCode;
use moon_server::domain::harness::{
    AcpCapabilities, AcpConfigChoice, AcpConfigOption, AcpMode, AcpModelOption,
};
use serde_json::{json, Value};


use crate::common::*;

fn builtin<'a>(items: &'a [Value], kind: &str) -> &'a Value {
    items
        .iter()
        .find(|item| item["kind"] == kind)
        .unwrap_or_else(|| panic!("缺少内置 harness：{kind}"))
}

#[tokio::test]
async fn lists_builtin_and_unprobed_custom_harnesses() {
    let app = setup().await;
    let created = post(
        &app,
        "/api/custom-harnesses",
        json!({ "name": "未探测 ACP", "command": "node" }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let id = created.body["id"].as_i64().expect("创建应返回 id");

    let response = get(&app, "/api/harnesses/capabilities").await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);

    let builtin_items = response.body["builtin"].as_array().unwrap();
    assert_eq!(builtin_items.len(), 6);
    assert_eq!(builtin_items[0]["kind"], "codex");
    let moder = builtin(builtin_items, "moder");
    assert_eq!(moder["capabilities"]["nativeSystemPrompt"], true);
    assert_eq!(moder["capabilities"]["interactiveApproval"], true);
    assert_eq!(moder["capabilities"]["additionalDirectories"], true);
    let zcode = builtin(builtin_items, "zcode");
    assert_eq!(zcode["capabilities"]["resume"], true);
    assert_eq!(zcode["capabilities"]["nativeSystemPrompt"], false);
    assert_eq!(zcode["capabilities"]["interactiveApproval"], true);
    assert_eq!(zcode["capabilities"]["additionalDirectories"], false);
    let codex = builtin(builtin_items, "codex");
    assert_eq!(codex["capabilities"]["nativeSystemPrompt"], true);
    assert_eq!(codex["capabilities"]["interactiveApproval"], false);
    let kimi = builtin(builtin_items, "kimi-code");
    assert_eq!(
        kimi["capabilities"],
        json!({
            "resume": false,
            "nativeSystemPrompt": false,
            "interactiveApproval": false,
            "permissionModes": false,
            "modelSelection": false,
            "reasoningLevels": false,
            "additionalDirectories": false,
        })
    );

    let custom = response.body["custom"].as_array().unwrap();
    assert_eq!(custom.len(), 1);
    assert_eq!(custom[0]["id"], id);
    assert_eq!(custom[0]["name"], "未探测 ACP");
    assert_eq!(custom[0]["probedAt"], Value::Null);
    assert_eq!(
        custom[0]["capabilities"],
        json!({
            "resume": false,
            "nativeSystemPrompt": false,
            "interactiveApproval": true,
            "permissionModes": false,
            "modelSelection": false,
            "reasoningLevels": false,
            "additionalDirectories": true,
        })
    );
}

#[tokio::test]
async fn derives_custom_capabilities_from_probe_snapshot() {
    let app = setup().await;
    let created = post(
        &app,
        "/api/custom-harnesses",
        json!({ "name": "已探测 ACP", "command": "node" }),
    )
    .await;
    let id = created.body["id"].as_i64().expect("创建应返回 id");

    let snapshot = AcpCapabilities {
        models: vec![AcpModelOption {
            value: "m1".to_string(),
            name: "Model 1".to_string(),
        }],
        modes: vec![AcpMode {
            id: "plan".to_string(),
            name: "Plan".to_string(),
        }],
        config_options: vec![AcpConfigOption {
            id: "thought_level".to_string(),
            name: "思考等级".to_string(),
            category: Some("reasoning".to_string()),
            option_type: Some("select".to_string()),
            current_value: None,
            options: vec![AcpConfigChoice {
                value: "high".to_string(),
                name: "High".to_string(),
            }],
        }],
        load_session: true,
        native_system_prompt: true,
        ..AcpCapabilities::default()
    };
    app.state
        .custom_harness_store
        .save_capabilities(id, &snapshot, 1_700_000_000_000)
        .await
        .expect("写入探测快照");

    let response = get(&app, "/api/harnesses/capabilities").await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    let custom = response.body["custom"].as_array().unwrap();
    assert_eq!(custom.len(), 1);
    assert_eq!(custom[0]["probedAt"], 1_700_000_000_000_i64);
    assert_eq!(
        custom[0]["capabilities"],
        json!({
            "resume": true,
            "nativeSystemPrompt": true,
            "interactiveApproval": true,
            "permissionModes": true,
            "modelSelection": true,
            "reasoningLevels": true,
            "additionalDirectories": true,
        })
    );
}
