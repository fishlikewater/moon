//! zcode app-server 审批接线：三模式策略、人工选择与取消回退。
//!
//! 假 app-server 按真实帧结构发出 `interaction/requestPermission`，记录适配器
//! 回写的 `result`；断言依据真实帧的 option `response` 结构（allow/deny）。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use moon_server::adapters::zcode::ZcodeAdapter;
use moon_server::adapters::HarnessAdapter;
use moon_server::domain::agent::ModelConfig;
use moon_server::domain::interaction::{
    InteractionBroker, InteractionDecision, InteractionFuture, InteractionRequest,
};
use moon_server::domain::room::RoomPermissionMode;
use moon_server::domain::run_event::{RunEvent, RunInput};
use serde_json::{json, Value};

const REPLAY_BIN: &str = env!("CARGO_BIN_EXE_moon-replay");
const FIXTURE_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/frames");

struct EnvGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
    _guard: crate::common::EnvLockGuard,
}

impl EnvGuard {
    fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let guard = crate::common::env_lock();
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous, _guard: guard }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var(self.key, value),
            None => std::env::remove_var(self.key),
        }
    }
}

/// 记录请求并按预设决策应答的 broker；`delay` 用于模拟用户迟迟不选。
struct RecordingBroker {
    decision: InteractionDecision,
    requests: Mutex<Vec<InteractionRequest>>,
    delay: Option<Duration>,
}

impl RecordingBroker {
    fn new(decision: InteractionDecision) -> Arc<Self> {
        Arc::new(Self {
            decision,
            requests: Mutex::new(Vec::new()),
            delay: None,
        })
    }

    fn delayed(decision: InteractionDecision, delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            decision,
            requests: Mutex::new(Vec::new()),
            delay: Some(delay),
        })
    }

    fn requests(&self) -> Vec<InteractionRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl InteractionBroker for RecordingBroker {
    fn request(&self, request: InteractionRequest) -> InteractionFuture<'_> {
        self.requests.lock().unwrap().push(request);
        let decision = self.decision.clone();
        let delay = self.delay;
        Box::pin(async move {
            if let Some(delay) = delay {
                tokio::time::sleep(delay).await;
            }
            Ok(decision)
        })
    }
}

fn model_config(value: Value) -> Option<ModelConfig> {
    value.as_object().cloned()
}

/// 假 app-server：create → subscribe → send 后发权限请求，收到应答后收尾。
const FAKE_APP_SERVER: &str = r#"
const fs = require('fs');
const path = require('path');
let buffer = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf('\n')) >= 0) {
    const line = buffer.slice(0, index);
    buffer = buffer.slice(index + 1);
    if (!line.trim()) continue;
    const message = JSON.parse(line);
    if (message.method === 'session/create') {
      fs.writeFileSync(
        path.join(__dirname, 'session-mode.json'),
        JSON.stringify({ mode: message.params.mode })
      );
      process.stdout.write(JSON.stringify({
        id: message.id,
        result: { session: { sessionId: 'sess-approval' } },
      }) + '\n');
    } else if (message.method === 'session/subscribe' || message.method === 'session/setModel') {
      process.stdout.write(JSON.stringify({ id: message.id, result: {} }) + '\n');
    } else if (message.method === 'session/send') {
      process.stdout.write(JSON.stringify({ id: message.id, result: { accepted: true } }) + '\n');
      process.stdout.write(JSON.stringify({
        id: 'server-perm-1',
        method: 'interaction/requestPermission',
        params: {
          sessionId: 'sess-approval',
          requestId: 'perm-1',
          toolCallId: 'call-1',
          toolName: 'Bash',
          reason: 'High risk tools require explicit approval',
          riskLevel: 'high',
          input: { command: 'echo hi > approval.txt' },
          options: [
            {
              optionId: 'allow_once',
              kind: 'allow_once',
              name: 'Allow once',
              response: { decision: 'allow', reason: 'Approved once' },
            },
            {
              optionId: 'deny',
              kind: 'deny',
              name: 'Deny',
              response: { decision: 'deny', reason: 'Rejected by user' },
            },
          ],
        },
      }) + '\n');
    } else if (message.id === 'server-perm-1') {
      fs.writeFileSync(
        path.join(__dirname, 'permission-response.json'),
        JSON.stringify(message.result)
      );
      process.stdout.write(JSON.stringify({
        method: 'session/event',
        params: {
          sessionId: 'sess-approval',
          type: 'turn.completed',
          payload: { response: '完成', tokenCount: 3, toolCallCount: 1, duration: 1 },
        },
      }) + '\n');
    } else if (message.method) {
      process.stdout.write(JSON.stringify({ id: message.id, result: {} }) + '\n');
    }
  }
});
"#;

/// 重复帧假 app-server：send 后连续发两条同 `requestId` 的权限帧，模拟 zcode
/// 在等待应答期间的重发；收到两条应答后收尾。
const FAKE_APP_SERVER_DUPLICATE: &str = r#"
const fs = require('fs');
const path = require('path');
let buffer = '';
const responses = [];
process.stdin.setEncoding('utf8');
const permissionFrame = (id) => JSON.stringify({
  id,
  method: 'interaction/requestPermission',
  params: {
    sessionId: 'sess-approval',
    requestId: 'perm-1',
    toolCallId: 'call-1',
    toolName: 'Bash',
    reason: 'High risk tools require explicit approval',
    riskLevel: 'high',
    input: { command: 'echo hi > approval.txt' },
    options: [
      {
        optionId: 'allow_once',
        kind: 'allow_once',
        name: 'Allow once',
        response: { decision: 'allow', reason: 'Approved once' },
      },
      {
        optionId: 'deny',
        kind: 'deny',
        name: 'Deny',
        response: { decision: 'deny', reason: 'Rejected by user' },
      },
    ],
  },
}) + '\n';
process.stdin.on('data', (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf('\n')) >= 0) {
    const line = buffer.slice(0, index);
    buffer = buffer.slice(index + 1);
    if (!line.trim()) continue;
    const message = JSON.parse(line);
    if (message.method === 'session/create') {
      process.stdout.write(JSON.stringify({
        id: message.id,
        result: { session: { sessionId: 'sess-approval' } },
      }) + '\n');
    } else if (message.method === 'session/subscribe' || message.method === 'session/setModel') {
      process.stdout.write(JSON.stringify({ id: message.id, result: {} }) + '\n');
    } else if (message.method === 'session/send') {
      process.stdout.write(JSON.stringify({ id: message.id, result: { accepted: true } }) + '\n');
      process.stdout.write(permissionFrame('server-perm-1'));
      process.stdout.write(permissionFrame('server-perm-2'));
    } else if (message.id === 'server-perm-1' || message.id === 'server-perm-2') {
      responses.push({ id: message.id, result: message.result });
      fs.writeFileSync(
        path.join(__dirname, 'permission-responses.json'),
        JSON.stringify(responses)
      );
      if (responses.length === 2) {
        process.stdout.write(JSON.stringify({
          method: 'session/event',
          params: {
            sessionId: 'sess-approval',
            type: 'turn.completed',
            payload: { response: '完成', tokenCount: 3, toolCallCount: 1, duration: 1 },
          },
        }) + '\n');
      }
    } else if (message.method) {
      process.stdout.write(JSON.stringify({ id: message.id, result: {} }) + '\n');
    }
  }
});
"#;

struct Fixture {
    _root: tempfile::TempDir,
    workspace: std::path::PathBuf,
}

impl Fixture {
    fn new() -> Self {
        Self::with_script(FAKE_APP_SERVER)
    }

    fn with_script(script: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().to_path_buf();
        std::fs::write(workspace.join("fake-app-server.js"), script).unwrap();
        Self {
            _root: root,
            workspace,
        }
    }

    fn input(&self, mode: RoomPermissionMode) -> RunInput {
        self.input_with_timeout(mode, Duration::from_secs(30))
    }

    fn input_with_timeout(&self, mode: RoomPermissionMode, timeout: Duration) -> RunInput {
        RunInput {
            prompt: "请执行命令".to_string(),
            workspace_dir: self.workspace.to_string_lossy().into_owned(),
            additional_directories: Vec::new(),
            config: model_config(json!({
                "zcodeBin": self.workspace.join("fake-app-server.js").to_string_lossy(),
            })),
            session: None,
            permission_mode: Some(mode),
            timeout: Some(timeout),
            system_prompt: None,
            system_prompt_delivered: false,
            moon: None,
        }
    }

    fn session_mode(&self) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(self.workspace.join("session-mode.json"))
                .expect("假 app-server 应记录会话模式"),
        )
        .unwrap()
    }

    fn response(&self) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(self.workspace.join("permission-response.json"))
                .expect("假 app-server 应记录权限应答"),
        )
        .unwrap()
    }

    /// 重复帧脚本记录两条应答，用数组区分它们。
    fn responses(&self) -> Vec<Value> {
        serde_json::from_str(
            &std::fs::read_to_string(self.workspace.join("permission-responses.json"))
                .expect("假 app-server 应记录两条权限应答"),
        )
        .unwrap()
    }
}

async fn collect(
    adapter: &dyn HarnessAdapter,
    input: RunInput,
    broker: Option<Arc<dyn InteractionBroker>>,
) -> Vec<RunEvent> {
    let mut events = Vec::new();
    let mut stream = adapter.run_with_interactions(input, broker, None);
    while let Some(item) = stream.next().await {
        events.push(item.expect("假 app-server 不应返回错误"));
    }
    events
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn zcode_auto_permission_waits_for_selection() {
    let fixture = Fixture::new();
    let broker = RecordingBroker::new(InteractionDecision::selected("allow_once"));

    let events = collect(
        &ZcodeAdapter::new(None),
        fixture.input(RoomPermissionMode::Auto),
        Some(broker.clone()),
    )
    .await;

    assert_eq!(
        fixture.session_mode()["mode"], "edit",
        "auto 必须用 edit 模式：guarded 会直接放行全部工具，不再产生审批"
    );

    let requests = broker.requests();
    assert_eq!(requests.len(), 1, "auto 模式必须把请求交给人工");
    let request = &requests[0];
    assert_eq!(request.id, "perm-1");
    assert_eq!(request.title, "Bash 请求授权");
    assert_eq!(request.options.len(), 2);
    assert_eq!(request.options[0].id, "allow_once");
    assert_eq!(request.options[1].kind, "deny");
    assert!(request.expires_at > 0, "交互请求必须携带过期时间");
    let detail = request.detail.as_deref().unwrap_or_default();
    assert!(detail.contains("high"), "详情应包含风险等级：{detail}");

    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::InteractionRequested { request } if request.id == "perm-1"
        )),
        "应先发出交互请求事件：{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::InteractionResolved { interaction_id, decision }
                if interaction_id == "perm-1"
                    && *decision == InteractionDecision::selected("allow_once")
        )),
        "应发出交互结果事件：{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, RunEvent::Final(text) if text == "完成")),
        "选择允许后运行应继续到结束：{events:?}"
    );

    let response = fixture.response();
    assert_eq!(response["decision"], "allow");
    assert_eq!(response["reason"], "Approved once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn zcode_plan_and_full_bypass_broker() {
    let fixture = Fixture::new();
    let plan_broker = RecordingBroker::new(InteractionDecision::selected("allow_once"));
    collect(
        &ZcodeAdapter::new(None),
        fixture.input(RoomPermissionMode::Plan),
        Some(plan_broker.clone()),
    )
    .await;
    assert!(plan_broker.requests().is_empty(), "plan 不应询问用户");
    assert_eq!(fixture.response()["decision"], "deny");
    assert_eq!(fixture.response()["reason"], "Rejected by user");

    std::fs::remove_file(fixture.workspace.join("permission-response.json")).unwrap();
    let full_broker = RecordingBroker::new(InteractionDecision::selected("deny"));
    collect(
        &ZcodeAdapter::new(None),
        fixture.input(RoomPermissionMode::Full),
        Some(full_broker.clone()),
    )
    .await;
    assert!(full_broker.requests().is_empty(), "full 不应询问用户");
    assert_eq!(fixture.response()["decision"], "allow");
    assert_eq!(fixture.response()["reason"], "Approved once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn zcode_permission_timeout_denies() {
    let fixture = Fixture::new();
    let broker = RecordingBroker::delayed(
        InteractionDecision::Cancelled,
        Duration::from_millis(50),
    );

    let events = collect(
        &ZcodeAdapter::new(None),
        fixture.input(RoomPermissionMode::Auto),
        Some(broker),
    )
    .await;

    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::InteractionResolved { interaction_id, decision }
                if interaction_id == "perm-1" && *decision == InteractionDecision::Cancelled
        )),
        "取消必须记录到事件流：{events:?}"
    );
    let response = fixture.response();
    assert_eq!(response["decision"], "deny", "超时/取消必须按拒绝回写");
    assert!(
        response["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("未获得人工批准"),
        "拒绝原因应说明未获批准：{response}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn zcode_approval_wait_pauses_run_timeout() {
    let fixture = Fixture::new();
    // 合并 suite 后同进程并发执行，node 启动与握手可能吃掉数百毫秒；预算放大到
    // 3s 覆盖该抖动。审批延迟保持为上限的 2 倍，确保等待期间确实超过运行上限，
    // 维持「等待审批暂停计时」的断言语义。
    let broker = RecordingBroker::delayed(
        InteractionDecision::selected("allow_once"),
        Duration::from_millis(6_000),
    );

    let events = collect(
        &ZcodeAdapter::new(None),
        fixture.input_with_timeout(RoomPermissionMode::Auto, Duration::from_millis(3_000)),
        Some(broker),
    )
    .await;

    assert!(
        events
            .iter()
            .any(|event| matches!(event, RunEvent::Final(text) if text == "完成")),
        "等待审批超过运行上限时不应被终止：{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn zcode_auto_without_broker_denies() {
    let fixture = Fixture::new();
    let events = collect(&ZcodeAdapter::new(None), fixture.input(RoomPermissionMode::Auto), None).await;

    assert!(
        !events
            .iter()
            .any(|event| matches!(event, RunEvent::InteractionRequested { .. })),
        "无 broker 时不发交互事件：{events:?}"
    );
    assert_eq!(fixture.response()["decision"], "deny");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replays_real_zcode_permission_fixture() {
    let _guard = crate::common::env_lock();
    let _transport = EnvGuard::set("MOON_ZCODE_TRANSPORT", "app-server");
    let _fixture = EnvGuard::set(
        "MOON_REPLAY_FIXTURE",
        format!("{FIXTURE_DIR}/real-zcode-permission.jsonl"),
    );
    let _protocol = EnvGuard::set("MOON_REPLAY_PROTOCOL", "zcode");
    let root = tempfile::tempdir().unwrap();
    let workspace = root.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let broker = RecordingBroker::new(InteractionDecision::selected("allow_once"));

    let events = collect(
        &ZcodeAdapter::new(None),
        RunInput {
            prompt: "必须使用 Bash 工具执行这条命令".to_string(),
            workspace_dir: workspace.to_string_lossy().into_owned(),
            additional_directories: Vec::new(),
            config: model_config(json!({ "zcodeBin": REPLAY_BIN })),
            session: None,
            permission_mode: Some(RoomPermissionMode::Auto),
            timeout: Some(Duration::from_secs(30)),
            system_prompt: None,
            system_prompt_delivered: false,
            moon: None,
        },
        Some(broker.clone()),
    )
    .await;

    let requests = broker.requests();
    assert_eq!(requests.len(), 1, "真实夹具应触发一次权限审批");
    assert_eq!(requests[0].id, "perm_8be62d14-26a5-40b2-ac4c-c5eed86042df");
    assert_eq!(requests[0].options[0].kind, "allow_once");
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::InteractionResolved { decision, .. }
                if *decision == InteractionDecision::selected("allow_once")
        )),
        "真实夹具回放应完成审批：{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn zcode_duplicate_permission_frames_replay_first_decision() {
    let fixture = Fixture::with_script(FAKE_APP_SERVER_DUPLICATE);
    let broker = RecordingBroker::delayed(
        InteractionDecision::selected("allow_once"),
        Duration::from_millis(300),
    );

    let events = collect(
        &ZcodeAdapter::new(None),
        fixture.input(RoomPermissionMode::Auto),
        Some(broker.clone()),
    )
    .await;

    assert_eq!(
        broker.requests().len(),
        1,
        "同一 requestId 的重复帧不应重复询问用户：{:?}",
        broker.requests()
    );
    let responses = fixture.responses();
    assert_eq!(responses.len(), 2, "两条重复帧都必须收到应答");
    assert_eq!(responses[0]["id"], "server-perm-1");
    assert_eq!(responses[1]["id"], "server-perm-2");
    assert_eq!(responses[0]["result"]["decision"], "allow");
    assert_eq!(
        responses[1]["result"]["decision"], "allow",
        "重复帧必须回放首次决策：{responses:?}"
    );

    let requested = events
        .iter()
        .filter(|event| matches!(event, RunEvent::InteractionRequested { .. }))
        .count();
    assert_eq!(requested, 1, "重复帧不应产生新的交互事件：{events:?}");
    let resolved = events
        .iter()
        .filter(|event| matches!(event, RunEvent::InteractionResolved { .. }))
        .count();
    assert_eq!(resolved, 1, "重复帧不应产生新的结果事件：{events:?}");
    assert!(
        events
            .iter()
            .any(|event| matches!(event, RunEvent::Final(text) if text == "完成")),
        "重复帧回放后运行应正常结束：{events:?}"
    );
}
