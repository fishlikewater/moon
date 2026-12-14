//! ACP 审批接线：`session/request_permission` 的三模式策略与人工选择。
//!
//! 用 tests/fixtures/acp_fake_agent.mjs 的 `PERMISSION` 分支走真实进程：
//! agent 把收到的权限结果回显为 `PERM_OK:<optionId>` 或 `PERM_CANCELLED`。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use moon_server::adapters::{AcpAdapter, HarnessAdapter};
use moon_server::db::Db;
use moon_server::domain::harness::CreateCustomHarnessInput;
use moon_server::domain::interaction::{
    InteractionBroker, InteractionDecision, InteractionFuture, InteractionKind, InteractionRequest,
};
use moon_server::domain::room::RoomPermissionMode;
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::{AppState, AppStateOptions};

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
    assert!(ok, "集成测试需要 PATH 中可用的 node 来运行 fake ACP agent");
}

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

struct TestHarness {
    adapter: Arc<dyn HarnessAdapter>,
    workspace: PathBuf,
    _dir: tempfile::TempDir,
}

async fn setup() -> TestHarness {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    let state =
        AppState::new_with_options(db, dir.path().join("sessions"), AppStateOptions::default())
            .await
            .unwrap();
    let workspace = dir.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let harness = state
        .custom_harness_store
        .create(CreateCustomHarnessInput {
            name: "approval-acp".to_string(),
            command: "node".to_string(),
            args: vec![FAKE_AGENT_SCRIPT.to_string()],
            env: BTreeMap::new(),
        })
        .await
        .unwrap();
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        state.custom_harness_store.clone(),
        state.api_provider_store.clone(),
        Some(harness.id),
    ));
    TestHarness {
        adapter,
        workspace,
        _dir: dir,
    }
}

impl TestHarness {
    fn input(&self, mode: RoomPermissionMode) -> RunInput {
        self.input_with_timeout(mode, Duration::from_secs(30))
    }

    fn input_with_timeout(&self, mode: RoomPermissionMode, timeout: Duration) -> RunInput {
        RunInput {
            prompt: "PERMISSION".to_string(),
            workspace_dir: self.workspace.to_string_lossy().to_string(),
            additional_directories: Vec::new(),
            config: None,
            session: None,
            permission_mode: Some(mode),
            timeout: Some(timeout),
            system_prompt: None,
            system_prompt_delivered: false,
            moon: None,
        }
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
        events.push(item.expect("ACP 适配器不应返回错误"));
    }
    events
}

fn final_text(events: &[RunEvent]) -> Option<String> {
    events.iter().find_map(|event| match event {
        RunEvent::Final(text) => Some(text.clone()),
        _ => None,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acp_auto_permission_waits_for_selection() {
    require_node();
    let harness = setup().await;
    let broker = RecordingBroker::new(InteractionDecision::selected("allow-1"));

    let events = collect(
        harness.adapter.as_ref(),
        harness.input(RoomPermissionMode::Auto),
        Some(broker.clone()),
    )
    .await;

    let requests = broker.requests();
    assert_eq!(requests.len(), 1, "auto 模式必须把权限请求交给人工");
    let request = &requests[0];
    assert_eq!(request.kind, InteractionKind::Permission);
    assert_eq!(request.options.len(), 2);
    assert_eq!(request.options[0].id, "allow-1");
    assert_eq!(request.options[0].kind, "allow_once");
    assert_eq!(request.options[1].kind, "reject_once");
    assert!(request.expires_at > 0);
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::InteractionRequested { request } if request.id == "call-perm"
        )),
        "应先发出交互请求：{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::InteractionResolved { decision, .. }
                if *decision == InteractionDecision::selected("allow-1")
        )),
        "应记录人工选择：{events:?}"
    );
    assert_eq!(
        final_text(&events).as_deref(),
        Some("PERM_OK:allow-1"),
        "agent 应收到所选的 allow 选项：{events:?}"
    );

    // 拒绝所选：agent 应收到 reject 选项而不是取消。
    let reject_broker = RecordingBroker::new(InteractionDecision::selected("reject-1"));
    let events = collect(
        harness.adapter.as_ref(),
        harness.input(RoomPermissionMode::Auto),
        Some(reject_broker),
    )
    .await;
    assert_eq!(
        final_text(&events).as_deref(),
        Some("PERM_OK:reject-1"),
        "拒绝必须回传所选 reject 选项：{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acp_plan_permission_selects_reject() {
    require_node();
    let harness = setup().await;
    let broker = RecordingBroker::new(InteractionDecision::selected("allow-1"));

    let events = collect(
        harness.adapter.as_ref(),
        harness.input(RoomPermissionMode::Plan),
        Some(broker.clone()),
    )
    .await;

    assert!(broker.requests().is_empty(), "plan 不应询问用户");
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, RunEvent::InteractionRequested { .. })),
        "plan 不应发出交互请求：{events:?}"
    );
    assert_eq!(
        final_text(&events).as_deref(),
        Some("PERM_OK:reject-1"),
        "plan 应自动选拒绝选项：{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acp_full_permission_auto_allows() {
    require_node();
    let harness = setup().await;
    let broker = RecordingBroker::new(InteractionDecision::selected("reject-1"));

    let events = collect(
        harness.adapter.as_ref(),
        harness.input(RoomPermissionMode::Full),
        Some(broker.clone()),
    )
    .await;

    assert!(broker.requests().is_empty(), "full 不应询问用户");
    assert_eq!(
        final_text(&events).as_deref(),
        Some("PERM_OK:allow-1"),
        "full 应自动选允许选项：{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acp_approval_wait_pauses_run_timeout() {
    require_node();
    let harness = setup().await;
    // 合并 suite 后同进程并发执行，node 启动与握手可能吃掉数百毫秒；预算放大到
    // 3s 覆盖该抖动。审批延迟保持为上限的 2 倍，确保等待期间确实超过运行上限，
    // 维持「等待审批暂停计时」的断言语义。
    let broker = RecordingBroker::delayed(
        InteractionDecision::selected("allow-1"),
        Duration::from_millis(6_000),
    );

    let events = collect(
        harness.adapter.as_ref(),
        harness.input_with_timeout(
            RoomPermissionMode::Auto,
            Duration::from_millis(3_000),
        ),
        Some(broker),
    )
    .await;

    assert_eq!(
        final_text(&events).as_deref(),
        Some("PERM_OK:allow-1"),
        "等待审批超过运行上限时不应被终止：{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acp_auto_unknown_option_cancels() {
    require_node();
    let harness = setup().await;
    let broker = RecordingBroker::new(InteractionDecision::selected("not-an-option"));

    let events = collect(
        harness.adapter.as_ref(),
        harness.input(RoomPermissionMode::Auto),
        Some(broker),
    )
    .await;

    assert_eq!(
        final_text(&events).as_deref(),
        Some("PERM_CANCELLED"),
        "未知 optionId 必须按取消处理：{events:?}"
    );
}
