//! 自定义 ACP agent 注册表 API 与 acp 智能体校验集成测试。

use std::sync::Arc;

use axum::http::StatusCode;
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::error::AppError;
use serde_json::{json, Value};

use crate::common::*;

#[tokio::test]
async fn custom_harness_crud_and_validation() {
    let app = setup().await;

    // 创建：空白名称拒绝。
    let blank = post(&app, "/api/custom-harnesses", json!({"name": "  ", "command": "node"})).await;
    assert_eq!(blank.status, StatusCode::BAD_REQUEST, "{:?}", blank.body);
    let blank_command = post(
        &app,
        "/api/custom-harnesses",
        json!({"name": "x", "command": ""}),
    )
    .await;
    assert_eq!(
        blank_command.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        blank_command.body
    );

    // 创建：args/env 形状校验。
    let bad_args = post(
        &app,
        "/api/custom-harnesses",
        json!({"name": "x", "command": "node", "args": [1, 2]}),
    )
    .await;
    assert_eq!(bad_args.status, StatusCode::BAD_REQUEST);
    let bad_env = post(
        &app,
        "/api/custom-harnesses",
        json!({"name": "x", "command": "node", "env": {"KEY": 1}}),
    )
    .await;
    assert_eq!(bad_env.status, StatusCode::BAD_REQUEST);

    // 正常创建并回读。
    let created = post(
        &app,
        "/api/custom-harnesses",
        json!({
            "name": "我的 ACP agent",
            "command": "node",
            "args": ["agent.mjs", "--stdio"],
            "env": {"ACP_DEBUG": "1"},
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let harness_id = created.body["id"].as_i64().unwrap();
    assert_eq!(created.body["name"], "我的 ACP agent");
    assert_eq!(created.body["args"][0], "agent.mjs");
    assert_eq!(created.body["env"]["ACP_DEBUG"], "1");
    assert_eq!(created.body["agentCount"].as_i64(), Some(0), "新条目没有引用");
    assert_eq!(
        created.body["providerBridge"],
        Value::String("通用桥接".to_string()),
        "未识别 agent 落入通用桥接兜底"
    );

    // 再建一条验证列表按 id 升序。
    let second = post(
        &app,
        "/api/custom-harnesses",
        json!({"name": "第二个 agent", "command": "npx"}),
    )
    .await;
    assert_eq!(second.status, StatusCode::CREATED);
    let second_id = second.body["id"].as_i64().unwrap();
    assert!(second_id > harness_id, "自增 id 应递增");

    let list = get(&app, "/api/custom-harnesses").await;
    assert_eq!(list.status, StatusCode::OK);
    let items = list.body.as_array().unwrap();
    assert_eq!(items.len(), 2);
    let ids: Vec<i64> = items
        .iter()
        .map(|item| item["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![harness_id, second_id], "列表应按 id 升序");
    assert_eq!(agent_count(&list.body, harness_id), 0);
    assert_eq!(agent_count(&list.body, second_id), 0);

    // 供应商桥接展示名由 command/args 查询期实时派生（不落库）：
    // 改成 Qoder CLI 指纹即带出，清除指纹即回 null。
    let bridged = patch(
        &app,
        &format!("/api/custom-harnesses/{second_id}"),
        json!({
            "command": "npx.cmd",
            "args": ["-y", "@qoder-ai/qodercli@1.1.107", "--acp"]
        }),
    )
    .await;
    assert_eq!(bridged.status, StatusCode::OK, "{:?}", bridged.body);
    assert_eq!(
        bridged.body["providerBridge"], "Qoder CLI",
        "桥接展示名应由 command/args 实时派生"
    );
    // 读路径（GET 详情与列表走 map_row）同样必须带出派生字段：
    // 前端唯一数据源是查询响应，缺失会让桥接判定静默失效。
    let fetched = get(&app, &format!("/api/custom-harnesses/{second_id}")).await;
    assert_eq!(fetched.status, StatusCode::OK, "{:?}", fetched.body);
    assert_eq!(
        fetched.body["providerBridge"], "Qoder CLI",
        "GET 详情应带出桥接展示名"
    );
    let list_after = get(&app, "/api/custom-harnesses").await;
    assert_eq!(list_after.status, StatusCode::OK);
    assert_eq!(
        list_after
            .body
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"].as_i64() == Some(second_id))
            .expect("列表应包含该条目")["providerBridge"],
        "Qoder CLI",
        "列表应带出桥接展示名"
    );
    let unbridged = patch(
        &app,
        &format!("/api/custom-harnesses/{second_id}"),
        json!({"command": "npx", "args": []}),
    )
    .await;
    assert_eq!(unbridged.status, StatusCode::OK, "{:?}", unbridged.body);
    assert_eq!(
        unbridged.body["providerBridge"],
        Value::String("通用桥接".to_string()),
        "清除 qoder 指纹后回退通用桥接兜底"
    );
    let fetched_again = get(&app, &format!("/api/custom-harnesses/{second_id}")).await;
    assert_eq!(
        fetched_again.body["providerBridge"],
        Value::String("通用桥接".to_string()),
        "清除指纹后 GET 详情回通用桥接兜底"
    );

    // 更新：部分字段。
    let updated = patch(
        &app,
        &format!("/api/custom-harnesses/{harness_id}"),
        json!({"command": "npx", "args": ["-y", "acp-agent"]}),
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK, "{:?}", updated.body);
    assert_eq!(updated.body["command"], "npx");
    assert_eq!(updated.body["name"], "我的 ACP agent", "未传字段应保持原值");
    assert_eq!(updated.body["args"][1], "acp-agent");
    assert_eq!(updated.body["agentCount"].as_i64(), Some(0));

    // 删除被引用的定义：409。
    let agent = post(
        &app,
        "/api/agents",
        json!({
            "name": "acp-成员",
            "persona": "自定义 ACP 成员",
            "harness": "acp",
            "customHarnessId": harness_id,
        }),
    )
    .await;
    assert_eq!(agent.status, StatusCode::CREATED, "{:?}", agent.body);

    // 引用数是实时统计：创建引用后列表与 PATCH 响应都应反映。
    let list = get(&app, "/api/custom-harnesses").await;
    assert_eq!(agent_count(&list.body, harness_id), 1);
    let renamed = patch(
        &app,
        &format!("/api/custom-harnesses/{harness_id}"),
        json!({"name": "改名后的 agent"}),
    )
    .await;
    assert_eq!(renamed.status, StatusCode::OK, "{:?}", renamed.body);
    assert_eq!(
        renamed.body["agentCount"].as_i64(),
        Some(1),
        "PATCH 响应应携带当前引用数"
    );

    let in_use = delete(&app, &format!("/api/custom-harnesses/{harness_id}")).await;
    assert_eq!(in_use.status, StatusCode::CONFLICT, "{:?}", in_use.body);

    // 第二个引用：引用数变为 2。
    let second_agent = post(
        &app,
        "/api/agents",
        json!({
            "name": "acp-成员-2",
            "persona": "第二个引用",
            "harness": "acp",
            "customHarnessId": harness_id,
        }),
    )
    .await;
    assert_eq!(
        second_agent.status,
        StatusCode::CREATED,
        "{:?}",
        second_agent.body
    );
    let list = get(&app, "/api/custom-harnesses").await;
    assert_eq!(agent_count(&list.body, harness_id), 2);

    // 解绑后再删成功。
    let detached = patch(
        &app,
        &format!("/api/agents/{}", agent.body["id"].as_i64().unwrap()),
        json!({"harness": "fake"}),
    )
    .await;
    assert_eq!(detached.status, StatusCode::OK, "{:?}", detached.body);
    // 离开 acp 后绑定应被自动清空。
    assert_eq!(detached.body["customHarnessId"], Value::Null);

    let list = get(&app, "/api/custom-harnesses").await;
    assert_eq!(agent_count(&list.body, harness_id), 1);

    let detached_second = patch(
        &app,
        &format!("/api/agents/{}", second_agent.body["id"].as_i64().unwrap()),
        json!({"harness": "fake"}),
    )
    .await;
    assert_eq!(
        detached_second.status,
        StatusCode::OK,
        "{:?}",
        detached_second.body
    );
    let list = get(&app, "/api/custom-harnesses").await;
    assert_eq!(
        agent_count(&list.body, harness_id),
        0,
        "全部解绑后引用数应实时归零"
    );

    let removed = delete(&app, &format!("/api/custom-harnesses/{harness_id}")).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);

    let missing = delete(&app, &format!("/api/custom-harnesses/{harness_id}")).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

/// 从注册表响应中取指定 id 的引用数。
fn agent_count(body: &Value, harness_id: i64) -> i64 {
    body.as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"].as_i64() == Some(harness_id))
        .and_then(|item| item["agentCount"].as_i64())
        .unwrap_or_else(|| panic!("注册表响应缺少 id={harness_id} 的条目"))
}

#[tokio::test]
async fn acp_agent_requires_existing_custom_harness() {
    let app = setup().await;

    // 无 customHarnessId：400。
    let missing = post(
        &app,
        "/api/agents",
        json!({"name": "a1", "persona": "p", "harness": "acp"}),
    )
    .await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST, "{:?}", missing.body);

    // 指向不存在的定义：400。
    let dangling = post(
        &app,
        "/api/agents",
        json!({"name": "a2", "persona": "p", "harness": "acp", "customHarnessId": 999}),
    )
    .await;
    assert_eq!(dangling.status, StatusCode::BAD_REQUEST);

    // 非 acp harness 显式携带绑定：400（不静默忽略）。
    let misplaced = post(
        &app,
        "/api/agents",
        json!({"name": "a3", "persona": "p", "harness": "fake", "customHarnessId": 1}),
    )
    .await;
    assert_eq!(misplaced.status, StatusCode::BAD_REQUEST);

    // 合法创建并回读一致。
    let harness = post(
        &app,
        "/api/custom-harnesses",
        json!({"name": "gemini", "command": "gemini", "args": ["--experimental-acp"]}),
    )
    .await;
    assert_eq!(harness.status, StatusCode::CREATED);
    let harness_id = harness.body["id"].as_i64().unwrap();

    let agent = post(
        &app,
        "/api/agents",
        json!({
            "name": "acp-合法",
            "persona": "自定义 ACP 成员",
            "harness": "acp",
            "customHarnessId": harness_id,
        }),
    )
    .await;
    assert_eq!(agent.status, StatusCode::CREATED, "{:?}", agent.body);
    assert_eq!(agent.body["harness"], "acp");
    assert_eq!(agent.body["customHarnessId"].as_i64().unwrap(), harness_id);

    // 更新换成 acp 定义：生效。
    let other = post(
        &app,
        "/api/custom-harnesses",
        json!({"name": "claude-acp", "command": "npx", "args": ["claude-code-acp"]}),
    )
    .await;
    let other_id = other.body["id"].as_i64().unwrap();
    let rebound = patch(
        &app,
        &format!("/api/agents/{}", agent.body["id"].as_i64().unwrap()),
        json!({"customHarnessId": other_id}),
    )
    .await;
    assert_eq!(rebound.status, StatusCode::OK, "{:?}", rebound.body);
    assert_eq!(rebound.body["customHarnessId"].as_i64().unwrap(), other_id);
}

#[tokio::test]
async fn acp_model_catalog_is_unavailable_with_hint() {
    let app = setup().await;
    let response = get(&app, "/api/harnesses/acp/models").await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["harness"], "acp");
    assert_eq!(response.body["available"], false);
    let message = response.body["message"].as_str().unwrap();
    assert!(message.contains("agent"), "说明应指向 agent 侧模型：{message}");
}

const FAKE_AGENT_SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/acp_fake_agent.mjs"
);

fn require_node() {
    let ok = std::process::Command::new("node")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    assert!(ok, "探测测试需要 PATH 中可用的 node 来运行 fake ACP agent");
}

#[tokio::test]
async fn probe_capabilities_persist_and_failure_keeps_cache() {
    require_node();
    let app = setup().await;

    let created = post(
        &app,
        "/api/custom-harnesses",
        json!({
            "name": "fake-acp",
            "command": "node",
            "args": [FAKE_AGENT_SCRIPT, "--mode", "record"],
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let id = created.body["id"].as_i64().unwrap();

    let probe = post_empty(&app, &format!("/api/custom-harnesses/{id}/probe")).await;
    assert_eq!(probe.status, StatusCode::OK, "{:?}", probe.body);
    assert_eq!(probe.body["models"].as_array().unwrap().len(), 2);
    assert_eq!(probe.body["modes"].as_array().unwrap().len(), 4);
    assert_eq!(probe.body["configOptions"].as_array().unwrap().len(), 2);
    assert_eq!(probe.body["currentModeId"], "default");
    assert_eq!(probe.body["currentModelId"], "m1");
    let probed_at = probe.body["probedAt"].as_i64().unwrap();
    assert!(probed_at > 0, "probedAt 应为 epoch 毫秒：{probed_at}");

    // GET 单条返回同一份缓存。
    let fetched = get(&app, &format!("/api/custom-harnesses/{id}")).await;
    assert_eq!(fetched.status, StatusCode::OK, "{:?}", fetched.body);
    assert_eq!(fetched.body["capabilities"]["models"][1]["value"], "m2");
    assert_eq!(fetched.body["probedAt"].as_i64(), Some(probed_at));

    // 失败探测不覆盖旧缓存。
    let broken = patch(
        &app,
        &format!("/api/custom-harnesses/{id}"),
        json!({"args": ["missing-script.mjs"]}),
    )
    .await;
    assert_eq!(broken.status, StatusCode::OK, "{:?}", broken.body);
    let failed = post_empty(&app, &format!("/api/custom-harnesses/{id}/probe")).await;
    assert_eq!(
        failed.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{:?}",
        failed.body
    );

    let cached = get(&app, &format!("/api/custom-harnesses/{id}")).await;
    assert_eq!(cached.body["capabilities"]["models"][0]["value"], "m1");
    assert_eq!(cached.body["probedAt"].as_i64(), Some(probed_at), "旧缓存不应被覆盖");
}

#[tokio::test]
async fn probe_failure_persists_declared_auth_methods() {
    require_node();
    let app = setup().await;

    let created = post(
        &app,
        "/api/custom-harnesses",
        json!({
            "name": "fake-auth",
            "command": "node",
            "args": [
                FAKE_AGENT_SCRIPT,
                "--auth-method", "agent:qodercli-login:Use qodercli login",
                "--auth-method", "terminal:oauth:OAuth",
                "--fail-session-new",
            ],
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let id = created.body["id"].as_i64().unwrap();
    assert_eq!(created.body["authMethods"], json!([]), "新建条目没有声明");

    let probe = post_empty(&app, &format!("/api/custom-harnesses/{id}/probe")).await;
    assert_eq!(
        probe.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{:?}",
        probe.body
    );

    let fetched = get(&app, &format!("/api/custom-harnesses/{id}")).await;
    assert_eq!(fetched.status, StatusCode::OK, "{:?}", fetched.body);
    assert_eq!(fetched.body["capabilities"], Value::Null, "失败不写能力快照");
    let methods = fetched.body["authMethods"].as_array().unwrap();
    assert_eq!(methods.len(), 2, "{:?}", fetched.body);
    assert_eq!(methods[0]["id"], "qodercli-login");
    assert_eq!(methods[0]["kind"], "agent");
    assert_eq!(methods[0]["loginCommand"], Value::Null);
    assert_eq!(methods[1]["id"], "oauth");
    assert_eq!(methods[1]["kind"], "terminal");
    assert_eq!(methods[1]["args"], json!([]));
    let message = fetched.body["probeError"].as_str().unwrap();
    assert!(
        message.contains("可用认证方式"),
        "失败文案应保留认证方式提示：{message}"
    );
}

#[tokio::test]
async fn get_custom_harness_returns_404_when_missing() {
    let app = setup().await;
    let response = get(&app, "/api/custom-harnesses/999").await;
    assert_eq!(response.status, StatusCode::NOT_FOUND, "{:?}", response.body);
}

/// probe 的 timeoutSecs 必须是数字；预检失败响应携带结构化 issues 并落库。
#[tokio::test]
async fn probe_validates_timeout_secs_and_reports_preflight_issues() {
    let app = setup().await;
    let created = post(
        &app,
        "/api/custom-harnesses",
        json!({
            "name": "预检冒烟",
            "command": "moon-not-installed-agent",
            "args": [],
            "env": {},
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let id = created.body["id"].as_i64().unwrap();

    // timeoutSecs 非数字：路由层直接 400。
    let bad_timeout = post(
        &app,
        &format!("/api/custom-harnesses/{id}/probe"),
        json!({"timeoutSecs": "abc"}),
    )
    .await;
    assert_eq!(bad_timeout.status, StatusCode::BAD_REQUEST, "{:?}", bad_timeout.body);
    assert!(
        bad_timeout.body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("timeoutSecs"),
        "应提示 timeoutSecs 不合法：{:?}",
        bad_timeout.body
    );

    // 预检失败：400 + details.issues 数组（commandMissing），原因落库。
    let preflight_failed = post(
        &app,
        &format!("/api/custom-harnesses/{id}/probe"),
        json!({"timeoutSecs": 1}),
    )
    .await;
    assert_eq!(preflight_failed.status, StatusCode::BAD_REQUEST, "{:?}", preflight_failed.body);
    let issues = preflight_failed.body["error"]["details"]["issues"]
        .as_array()
        .expect("预检失败应携带 issues 数组");
    assert_eq!(issues[0]["kind"], "commandMissing");
    assert!(issues[0]["message"].as_str().unwrap().contains("找不到命令"));

    let cached = get(&app, &format!("/api/custom-harnesses/{id}")).await;
    assert!(
        cached.body["probeError"]
            .as_str()
            .unwrap()
            .contains("找不到命令"),
        "失败原因应落库：{:?}",
        cached.body
    );
    assert!(cached.body["probeFailedAt"].as_i64().is_some());
}

/// 预检失败（命令不存在）没有新声明，不得清空上一次探测写入的认证方式。
#[tokio::test]
async fn preflight_failure_keeps_previous_auth_methods() {
    require_node();
    let app = setup().await;
    let created = post(
        &app,
        "/api/custom-harnesses",
        json!({
            "name": "fake-auth",
            "command": "node",
            "args": [
                FAKE_AGENT_SCRIPT,
                "--auth-method", "agent:qodercli-login:Use qodercli login",
                "--auth-method", "terminal:oauth:OAuth",
            ],
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let id = created.body["id"].as_i64().unwrap();

    let probe = post_empty(&app, &format!("/api/custom-harnesses/{id}/probe")).await;
    assert_eq!(probe.status, StatusCode::OK, "{:?}", probe.body);
    let probed = get(&app, &format!("/api/custom-harnesses/{id}")).await;
    assert_eq!(
        probed.body["authMethods"].as_array().unwrap().len(),
        2,
        "成功探测应落库两条声明：{:?}",
        probed.body
    );

    // 只改坏命令、保留 args：预检失败且没有新声明可写。
    let broken = patch(
        &app,
        &format!("/api/custom-harnesses/{id}"),
        json!({"command": "moon-not-installed-agent"}),
    )
    .await;
    assert_eq!(broken.status, StatusCode::OK, "{:?}", broken.body);
    // PATCH 响应的 loginCommand 按新 command 重算，与随后 GET 一致。
    let patched_methods = broken.body["authMethods"].as_array().unwrap();
    let patched_login = patched_methods[1]["loginCommand"].as_str().unwrap();
    assert!(
        patched_login.contains("moon-not-installed-agent"),
        "PATCH 响应应使用新命令派生：{patched_login}"
    );
    let fetched_after_patch = get(&app, &format!("/api/custom-harnesses/{id}")).await;
    assert_eq!(
        patched_methods[1]["loginCommand"],
        fetched_after_patch.body["authMethods"][1]["loginCommand"],
        "PATCH 响应与 GET 的派生结果应一致"
    );

    let failed = post_empty(&app, &format!("/api/custom-harnesses/{id}/probe")).await;
    assert_eq!(
        failed.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        failed.body
    );
    assert!(
        failed.body["error"]["details"]["issues"][0]["kind"] == "commandMissing",
        "{:?}",
        failed.body
    );

    let kept = get(&app, &format!("/api/custom-harnesses/{id}")).await;
    assert!(
        kept.body["probeError"]
            .as_str()
            .unwrap()
            .contains("找不到命令"),
        "失败原因应更新：{:?}",
        kept.body
    );
    let methods = kept.body["authMethods"].as_array().unwrap();
    assert_eq!(
        methods.len(),
        2,
        "预检失败不得清空旧声明：{:?}",
        kept.body
    );
    assert_eq!(methods[0]["id"], "qodercli-login");
    assert_eq!(methods[1]["id"], "oauth");
}

/// 未探测的旧行（auth_methods_json 为 NULL）经 map_row 读出空数组，
/// 列表与单条一致。
#[tokio::test]
async fn unprobed_harness_reads_empty_auth_methods_from_row() {
    let app = setup().await;
    let created = post(
        &app,
        "/api/custom-harnesses",
        json!({"name": "未探测", "command": "node", "args": []}),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let id = created.body["id"].as_i64().unwrap();

    let fetched = get(&app, &format!("/api/custom-harnesses/{id}")).await;
    assert_eq!(fetched.status, StatusCode::OK, "{:?}", fetched.body);
    assert_eq!(
        fetched.body["authMethods"],
        json!([]),
        "NULL 列应映射为空数组：{:?}",
        fetched.body
    );

    let listed = get(&app, "/api/custom-harnesses").await;
    let item = listed
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"].as_i64() == Some(id))
        .expect("列表应包含新建条目");
    assert_eq!(item["authMethods"], json!([]), "{:?}", item);
}

/// 固定失败的适配器：每次运行返回同一条构造好的错误。
struct FailingAdapter {
    kind: HarnessKind,
    error: Arc<dyn Fn() -> AppError + Send + Sync>,
}

impl HarnessAdapter for FailingAdapter {
    fn kind(&self) -> HarnessKind {
        self.kind
    }

    fn run(&self, _input: RunInput) -> EventStream {
        let error = (self.error)();
        Box::pin(tokio_stream::iter(vec![Err::<RunEvent, AppError>(error)]))
    }
}

fn failing_factory(
    kind: HarnessKind,
    error: impl Fn() -> AppError + Send + Sync + 'static,
) -> AdapterFactory {
    let error: Arc<dyn Fn() -> AppError + Send + Sync> = Arc::new(error);
    Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(FailingAdapter {
            kind,
            error: Arc::clone(&error),
        }) as Arc<dyn HarnessAdapter>)
    })
}

fn harness_probe_state(body: &Value) -> (Value, Value) {
    (body["probeError"].clone(), body["probeFailedAt"].clone())
}

/// AC-002/AC-004：ACP 运行认证失败把错误回写到注册表；重新探测成功后清除。
#[tokio::test]
async fn acp_run_auth_failure_writes_back_and_reprobe_clears() {
    require_node();
    let app = setup().await;
    let created = post(
        &app,
        "/api/custom-harnesses",
        json!({
            "name": "fake-auth-run",
            "command": "node",
            "args": [
                FAKE_AGENT_SCRIPT,
                "--auth-method", "agent:qodercli-login:Use qodercli login",
                "--fail-session-new",
            ],
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let harness_id = created.body["id"].as_i64().unwrap();
    assert_eq!(
        harness_probe_state(&created.body),
        (Value::Null, Value::Null),
        "新建条目没有探测异常"
    );

    let agent = post(
        &app,
        "/api/agents",
        json!({
            "name": "acp-auth-fail",
            "persona": "运行期登录态过期",
            "harness": "acp",
            "customHarnessId": harness_id,
        }),
    )
    .await;
    assert_eq!(agent.status, StatusCode::CREATED, "{:?}", agent.body);
    let agent_id = agent.body["id"].as_i64().unwrap();
    let room = create_room(&app, "认证回写房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let posted = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({"content": "@acp-auth-fail 你好"}),
    )
    .await;
    assert_eq!(posted.status, StatusCode::ACCEPTED, "{:?}", posted.body);

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs[0]["status"], "failed", "{:?}", runs[0]);
    assert_eq!(runs[0]["failureKind"], "auth", "{:?}", runs[0]);

    // 运行期认证失败回写 probe_error/probe_failed_at，管理页引导随之出现。
    let fetched = get(&app, &format!("/api/custom-harnesses/{harness_id}")).await;
    assert_eq!(fetched.status, StatusCode::OK, "{:?}", fetched.body);
    let probe_error = fetched.body["probeError"]
        .as_str()
        .expect("运行认证失败应回写 probeError");
    assert!(
        probe_error.contains("401"),
        "回写文本应保留上游认证错误：{probe_error}"
    );
    assert!(
        fetched.body["probeFailedAt"].as_i64().is_some(),
        "回写应带时间戳：{:?}",
        fetched.body
    );

    // 重新检测成功走现有 save_capabilities SET NULL 链路，清除回写警示。
    let fixed = patch(
        &app,
        &format!("/api/custom-harnesses/{harness_id}"),
        json!({
            "args": [
                FAKE_AGENT_SCRIPT,
                "--auth-method", "agent:qodercli-login:Use qodercli login",
            ],
        }),
    )
    .await;
    assert_eq!(fixed.status, StatusCode::OK, "{:?}", fixed.body);
    let probe = post_empty(&app, &format!("/api/custom-harnesses/{harness_id}/probe")).await;
    assert_eq!(probe.status, StatusCode::OK, "{:?}", probe.body);
    let cleared = get(&app, &format!("/api/custom-harnesses/{harness_id}")).await;
    assert_eq!(
        harness_probe_state(&cleared.body),
        (Value::Null, Value::Null),
        "探测成功后应清除回写警示：{:?}",
        cleared.body
    );
}

/// AC-003：非 Auth 失败（限流）不回写注册表。
#[tokio::test]
async fn acp_run_non_auth_failure_keeps_probe_state() {
    let factory = failing_factory(HarnessKind::Acp, || {
        AppError::too_many_requests("HTTP 429 Too Many Requests")
    });
    let app = setup_with_adapter(Some(factory)).await;
    let created = post(
        &app,
        "/api/custom-harnesses",
        json!({"name": "限流不回写", "command": "node", "args": []}),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let harness_id = created.body["id"].as_i64().unwrap();

    let agent = post(
        &app,
        "/api/agents",
        json!({
            "name": "acp-rate-limited",
            "persona": "限流失败",
            "harness": "acp",
            "customHarnessId": harness_id,
        }),
    )
    .await;
    assert_eq!(agent.status, StatusCode::CREATED, "{:?}", agent.body);
    let agent_id = agent.body["id"].as_i64().unwrap();
    let room = create_room(&app, "限流房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let posted = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({"content": "@acp-rate-limited 你好"}),
    )
    .await;
    assert_eq!(posted.status, StatusCode::ACCEPTED, "{:?}", posted.body);

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs[0]["status"], "failed", "{:?}", runs[0]);
    assert_eq!(runs[0]["failureKind"], "rate_limit", "{:?}", runs[0]);

    let fetched = get(&app, &format!("/api/custom-harnesses/{harness_id}")).await;
    assert_eq!(
        harness_probe_state(&fetched.body),
        (Value::Null, Value::Null),
        "非认证失败不得回写：{:?}",
        fetched.body
    );
}

/// AC-003：非 ACP harness（zcode）认证失败不触碰注册表。
#[tokio::test]
async fn non_acp_harness_auth_failure_does_not_write_back() {
    let factory = failing_factory(HarnessKind::Zcode, || {
        AppError::unauthorized("HTTP 401 Unauthorized")
    });
    let app = setup_with_adapter(Some(factory)).await;
    let created = post(
        &app,
        "/api/custom-harnesses",
        json!({"name": "无关注册表行", "command": "node", "args": []}),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let harness_id = created.body["id"].as_i64().unwrap();

    let agent = post(
        &app,
        "/api/agents",
        json!({"name": "zcode-auth-fail", "persona": "内置 harness", "harness": "zcode"}),
    )
    .await;
    assert_eq!(agent.status, StatusCode::CREATED, "{:?}", agent.body);
    let agent_id = agent.body["id"].as_i64().unwrap();
    let room = create_room(&app, "内置失败房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let posted = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({"content": "@zcode-auth-fail 你好"}),
    )
    .await;
    assert_eq!(posted.status, StatusCode::ACCEPTED, "{:?}", posted.body);

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs[0]["status"], "failed", "{:?}", runs[0]);
    assert_eq!(runs[0]["failureKind"], "auth", "{:?}", runs[0]);

    let fetched = get(&app, &format!("/api/custom-harnesses/{harness_id}")).await;
    assert_eq!(
        harness_probe_state(&fetched.body),
        (Value::Null, Value::Null),
        "非 ACP harness 认证失败不得回写：{:?}",
        fetched.body
    );
}
