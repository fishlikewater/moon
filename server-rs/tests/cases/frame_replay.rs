//! 回放测试：三条传输路径只靠夹具与 `moon-replay` 跑通，不依赖 node 或真实 CLI。
//!
//! 夹具由 `frame_recording.rs` 的 `write_protocol_fixtures` 录制并清洗。

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use futures_util::StreamExt;
use moon_server::adapters::zcode::ZcodeAdapter;
use moon_server::adapters::{AcpAdapter, CodexAdapter, HarnessAdapter};
use moon_server::db::Db;
use moon_server::domain::harness::CreateCustomHarnessInput;
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::domain::session::RunSessionContext;
use moon_server::{AppState, AppStateOptions};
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

fn model_config(value: Value) -> Option<moon_server::domain::agent::ModelConfig> {
    value.as_object().cloned()
}

fn fixture(name: &str) -> PathBuf {
    Path::new(FIXTURE_DIR).join(name)
}

async fn collect_events(adapter: Arc<dyn HarnessAdapter>, input: RunInput) -> Vec<RunEvent> {
    let mut events = Vec::new();
    let mut stream = adapter.run(input);
    while let Some(item) = stream.next().await {
        events.push(item.expect("回放运行不应失败"));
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
async fn replays_acp_fixture_without_node() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    let state = AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions::default(),
    )
    .await
    .unwrap();
    let harness = state
        .custom_harness_store
        .create(CreateCustomHarnessInput {
            name: "replay-acp".to_string(),
            command: REPLAY_BIN.to_string(),
            args: vec![
                "--fixture".to_string(),
                fixture("acp-basic.jsonl").to_string_lossy().into_owned(),
                "--protocol".to_string(),
                "acp".to_string(),
            ],
            env: BTreeMap::new(),
        })
        .await
        .unwrap();
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        state.custom_harness_store.clone(),
        state.api_provider_store.clone(),
        Some(harness.id),
    ));

    let workspace = dir.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let events = collect_events(
        adapter,
        RunInput {
            prompt: "打个招呼".to_string(),
            workspace_dir: workspace.to_string_lossy().into_owned(),
            additional_directories: Vec::new(),
            config: None,
            session: None,
            permission_mode: None,
            timeout: None,
            system_prompt: None,
            system_prompt_delivered: false,
            moon: None,
        },
    )
    .await;

    assert!(
        matches!(events.first(), Some(RunEvent::Session(id)) if id.starts_with("sess-fake-")),
        "回放应产出夹具里的会话：{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, RunEvent::TextDelta(text) if text == "你好，")),
        "回放应流式输出夹具里的增量：{events:?}"
    );
    assert_eq!(
        final_text(&events).as_deref(),
        Some("你好，我是自定义 ACP agent"),
        "回放应拼接出夹具里的最终文本：{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replays_zcode_and_codex_fixtures() {
    let _guard = crate::common::env_lock();
    let _transport = EnvGuard::set("MOON_ZCODE_TRANSPORT", "app-server");
    let root = tempfile::tempdir().unwrap();

    let zcode_events = {
        let _fixture = EnvGuard::set("MOON_REPLAY_FIXTURE", fixture("zcode-basic.jsonl"));
        let _protocol = EnvGuard::set("MOON_REPLAY_PROTOCOL", "zcode");
        let workspace = root.path().join("zcode-workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        collect_events(
            Arc::new(ZcodeAdapter::new(None)),
            RunInput {
                prompt: "请回复".to_string(),
                workspace_dir: workspace.to_string_lossy().into_owned(),
                additional_directories: Vec::new(),
                config: model_config(json!({ "zcodeBin": REPLAY_BIN })),
                session: None,
                permission_mode: None,
                timeout: None,
                system_prompt: None,
                system_prompt_delivered: false,
                moon: None,
            },
        )
        .await
    };
    assert!(
        matches!(zcode_events.first(), Some(RunEvent::Session(id)) if id == "sess-frame-1"),
        "zcode 回放应产出夹具会话：{zcode_events:?}"
    );
    assert!(
        zcode_events
            .iter()
            .any(|event| matches!(event, RunEvent::TextDelta(text) if text == "你好")),
        "zcode 回放应输出增量：{zcode_events:?}"
    );
    assert_eq!(
        final_text(&zcode_events).as_deref(),
        Some("你好，世界"),
        "zcode 回放应输出最终文本：{zcode_events:?}"
    );

    let user_home = root.path().join("codex-user-home");
    std::fs::create_dir_all(&user_home).unwrap();
    std::fs::write(user_home.join("config.toml"), "model = \"fixture\"\n").unwrap();
    std::fs::write(user_home.join("auth.json"), "{\"token\":\"fixture\"}").unwrap();
    let codex_events = {
        let _fixture = EnvGuard::set("MOON_REPLAY_FIXTURE", fixture("codex-basic.jsonl"));
        let _protocol = EnvGuard::set("MOON_REPLAY_PROTOCOL", "codex");
        let _home = EnvGuard::set("MOON_CODEX_USER_HOME", &user_home);
        let workspace = root.path().join("codex-workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let storage = root.path().join("codex-session");
        collect_events(
            Arc::new(CodexAdapter::new(None)),
            RunInput {
                prompt: "请处理这个任务".to_string(),
                workspace_dir: workspace.to_string_lossy().into_owned(),
                additional_directories: Vec::new(),
                config: model_config(json!({ "codexBin": REPLAY_BIN })),
                session: Some(RunSessionContext {
                    harness_session_id: Some("thread-old".to_string()),
                    storage_dir: storage.to_string_lossy().into_owned(),
                    last_context_message_id: 0,
                    system_prompt_hash: None,
                }),
                permission_mode: None,
                timeout: None,
                system_prompt: None,
                system_prompt_delivered: false,
                moon: None,
            },
        )
        .await
    };
    assert!(
        matches!(codex_events.first(), Some(RunEvent::Session(id)) if id == "thread-frame"),
        "codex 回放应产出夹具会话：{codex_events:?}"
    );
    assert_eq!(
        final_text(&codex_events).as_deref(),
        Some("收到"),
        "codex 回放应输出最终文本：{codex_events:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replays_real_zcode_fixture() {
    let _guard = crate::common::env_lock();
    let _transport = EnvGuard::set("MOON_ZCODE_TRANSPORT", "app-server");
    let _fixture = EnvGuard::set("MOON_REPLAY_FIXTURE", fixture("real-zcode-basic.jsonl"));
    let _protocol = EnvGuard::set("MOON_REPLAY_PROTOCOL", "zcode");
    let root = tempfile::tempdir().unwrap();
    let workspace = root.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();

    let events = collect_events(
        Arc::new(ZcodeAdapter::new(None)),
        RunInput {
            prompt: "只回复两个字：收到".to_string(),
            workspace_dir: workspace.to_string_lossy().into_owned(),
            additional_directories: Vec::new(),
            config: model_config(json!({ "zcodeBin": REPLAY_BIN })),
            session: None,
            permission_mode: None,
            timeout: None,
            system_prompt: None,
            system_prompt_delivered: false,
            moon: None,
        },
    )
    .await;

    assert!(
        matches!(events.first(), Some(RunEvent::Session(id)) if id.starts_with("sess_")),
        "真实夹具回放应产出会话：{events:?}"
    );
    assert_eq!(
        final_text(&events).as_deref(),
        Some("收到"),
        "真实夹具回放应输出采集时的最终文本：{events:?}"
    );
}

#[test]
fn missing_fixture_and_unknown_method_fail_loudly() {
    let missing = Command::new(REPLAY_BIN)
        .args(["--fixture", "does-not-exist.jsonl", "--protocol", "acp"])
        .output()
        .expect("应能启动 moon-replay");
    assert!(!missing.status.success(), "缺失夹具应以非零码退出");
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("无法读取夹具"),
        "stderr 应说明夹具读取失败：{}",
        String::from_utf8_lossy(&missing.stderr)
    );

    let mut child = Command::new(REPLAY_BIN)
        .args([
            "--fixture",
            fixture("zcode-basic.jsonl")
                .to_string_lossy()
                .as_ref(),
            "--protocol",
            "acp",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("应能启动 moon-replay");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"nonexistent/method\"}\n")
        .unwrap();
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success(), "未知 method 应以非零码退出");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("nonexistent/method"),
        "stderr 应包含缺失的 method：{stderr}"
    );
}
