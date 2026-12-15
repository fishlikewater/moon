//! ACP 适配器集成测试：用 tests/fixtures/acp_fake_agent.mjs 走真实进程。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use moon_server::adapters::acp::probe_capabilities;
use moon_server::adapters::{AcpAdapter, AdapterFactory, HarnessAdapter};
use moon_server::db::Db;
use moon_server::domain::harness::{
    AcpCapabilities, AcpModelOption, CreateCustomHarnessInput, CustomHarness,
    UpdateCustomHarnessInput,
};
use moon_server::domain::room::RoomPermissionMode;
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::domain::session::RunSessionContext;
use moon_server::{AppState, AppStateOptions};
use serde_json::json;

const FAKE_AGENT_SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/acp_fake_agent.mjs"
);

/// fake agent 依赖 node；缺失时给出可操作的失败说明。
fn require_node() {
    let ok = std::process::Command::new("node")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    assert!(ok, "集成测试需要 PATH 中可用的 node 来运行 fake ACP agent");
}

/// node 绝对路径：桥接检测需要 command basename 或参数 token 命中，
/// 用绝对路径绕过 PATH 解析并保持命令可执行。
fn node_executable() -> String {
    let output = std::process::Command::new("node")
        .arg("-p")
        .arg("process.execPath")
        .output()
        .expect("node 应可执行");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

struct TestHarness {
    state: AppState,
    workspace: PathBuf,
    custom_harness_id: i64,
    dir: tempfile::TempDir,
}

async fn setup_fake_harness(extra_args: Vec<String>) -> TestHarness {
    setup_fake_harness_env(extra_args, BTreeMap::new()).await
}

async fn setup_fake_harness_env(
    extra_args: Vec<String>,
    env: BTreeMap<String, String>,
) -> TestHarness {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    let state =
        AppState::new_with_options(db, dir.path().join("sessions"), AppStateOptions::default())
            .await
            .unwrap();

    let workspace = dir.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();

    let mut args = vec![FAKE_AGENT_SCRIPT.to_string()];
    args.extend(extra_args);
    let harness = state
        .custom_harness_store
        .create(CreateCustomHarnessInput {
            name: "fake-acp".to_string(),
            command: "node".to_string(),
            args,
            env,
        })
        .await
        .unwrap();

    TestHarness {
        state,
        workspace,
        custom_harness_id: harness.id,
        dir,
    }
}

fn run_input(harness: &TestHarness, prompt: &str, session: Option<RunSessionContext>) -> RunInput {
    run_input_with_system_prompt(harness, prompt, session, None, false)
}

fn run_input_with_system_prompt(
    harness: &TestHarness,
    prompt: &str,
    session: Option<RunSessionContext>,
    system_prompt: Option<&str>,
    system_prompt_delivered: bool,
) -> RunInput {
    RunInput {
        prompt: prompt.to_string(),
        workspace_dir: harness.workspace.to_string_lossy().to_string(),
        additional_directories: Vec::new(),
        config: None,
        session,
        permission_mode: None,
        timeout: None,
        system_prompt: system_prompt.map(str::to_string),
        system_prompt_delivered,
        moon: None,
    }
}

async fn collect_events(adapter: Arc<dyn HarnessAdapter>, input: RunInput) -> Vec<RunEvent> {
    let mut events = Vec::new();
    let mut stream = adapter.run(input);
    while let Some(item) = stream.next().await {
        events.push(item.expect("适配器不应返回错误"));
    }
    events
}

fn final_text(events: &[RunEvent]) -> Option<String> {
    events.iter().find_map(|event| match event {
        RunEvent::Final(text) => Some(text.clone()),
        _ => None,
    })
}

fn recorded_requests(path: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("fake agent 记录应为合法 JSON"))
        .collect()
}

fn request_prompt_text(request: &serde_json::Value) -> String {
    request["params"]["prompt"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter(|block| block["type"] == "text")
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn request_system_prompt_text(request: &serde_json::Value) -> Option<String> {
    request["params"]["systemPrompt"]["content"]
        .as_array()?
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .next()
        .map(str::to_string)
}

#[tokio::test]
async fn acp_adapter_emits_expected_event_sequence() {
    require_node();
    let harness = setup_fake_harness(Vec::new()).await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let events = collect_events(adapter, run_input(&harness, "打个招呼", None)).await;

    // 会话事件在前。
    let RunEvent::Session(session_id) = &events[0] else {
        panic!("第一个事件应为 Session，实际：{events:?}");
    };
    assert!(session_id.starts_with("sess-fake-"));

    assert!(
        events
            .iter()
            .any(|event| matches!(event, RunEvent::Reasoning(text) if text.contains("正在思考"))),
        "缺少思考事件：{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(event,
            RunEvent::ToolStart { tool_call_id, name, .. }
            if tool_call_id == "call-1" && name == "列出文件")),
        "缺少工具开始事件：{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, RunEvent::ToolEnd { ok: true, .. })),
        "缺少工具结束事件：{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::ToolStart { input, .. }
                if input == &json!({ "kind": "read", "status": "in_progress" })
        )),
        "无 rawInput 时保持既有工具输入形状：{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::ToolEnd {
                tool_call_id: Some(id),
                ok: true,
                detail,
                ..
            } if id == "call-1" && detail == "completed"
        )),
        "无 content 时工具结果回退状态词：{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::Usage {
                token_count: Some(42),
                context_size: Some(1000),
                ..
            }
        )),
        "缺少用量事件：{events:?}"
    );

    // 增量拼接与最终结论一致。
    let streamed: String = events
        .iter()
        .filter_map(|event| match event {
            RunEvent::TextDelta(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    let final_text = final_text(&events).expect("应有 Final 事件");
    assert_eq!(streamed, final_text);
    assert!(final_text.contains("我是自定义 ACP agent"));
}

#[tokio::test]
async fn runtime_session_new_overwrites_stale_capability_snapshot() {
    require_node();
    let harness = setup_fake_harness(vec![
        "--auth-method".to_string(),
        "agent:oauth-personal:Sign in".to_string(),
        "--system-prompt".to_string(),
    ])
    .await;
    let stale = AcpCapabilities {
        models: vec![AcpModelOption {
            value: "old-model".to_string(),
            name: "Old Model".to_string(),
        }],
        current_model_id: Some("old-model".to_string()),
        ..AcpCapabilities::default()
    };
    harness
        .state
        .custom_harness_store
        .save_capabilities(harness.custom_harness_id, &stale, 1)
        .await
        .unwrap();
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let events = collect_events(adapter, run_input(&harness, "打个招呼", None)).await;
    assert!(final_text(&events).is_some());

    let saved = harness
        .state
        .custom_harness_store
        .get_by_id(harness.custom_harness_id)
        .await
        .unwrap()
        .expect("harness 应存在");
    let capabilities = saved.capabilities.expect("运行时快照应回写");
    assert_eq!(capabilities.current_model_id.as_deref(), Some("m1"));
    assert_eq!(
        capabilities
            .models
            .iter()
            .map(|model| model.value.as_str())
            .collect::<Vec<_>>(),
        vec!["m1", "m2"]
    );
    // initialize 声明不属于 session/new 响应，回写时必须保留。
    assert!(capabilities.load_session, "loadSession 应保留");
    assert!(
        capabilities.native_system_prompt,
        "systemPrompt 声明应保留"
    );
    assert_eq!(capabilities.auth_methods.len(), 1);
    assert_eq!(capabilities.auth_methods[0].id, "oauth-personal");
    assert!(saved.probed_at.unwrap_or(0) > 1, "probed_at 应更新");
}

#[tokio::test]
async fn runtime_session_load_keeps_snapshot_untouched() {
    require_node();
    let harness = setup_fake_harness(Vec::new()).await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let first = collect_events(adapter.clone(), run_input(&harness, "第一问", None)).await;
    let first_session = first
        .iter()
        .find_map(|event| match event {
            RunEvent::Session(id) => Some(id.clone()),
            _ => None,
        })
        .expect("第一次运行应有会话事件");

    let stale = AcpCapabilities {
        models: vec![AcpModelOption {
            value: "old-model".to_string(),
            name: "Old Model".to_string(),
        }],
        current_model_id: Some("old-model".to_string()),
        ..AcpCapabilities::default()
    };
    harness
        .state
        .custom_harness_store
        .save_capabilities(harness.custom_harness_id, &stale, 7)
        .await
        .unwrap();

    let storage_dir = harness.dir.path().join("session-storage");
    std::fs::create_dir_all(&storage_dir).unwrap();
    let second = collect_events(
        adapter,
        run_input(
            &harness,
            "第二问",
            Some(RunSessionContext {
                harness_session_id: Some(first_session),
                storage_dir: storage_dir.to_string_lossy().to_string(),
                last_context_message_id: 0,
                system_prompt_hash: None,
            }),
        ),
    )
    .await;
    assert!(final_text(&second).is_some());

    let saved = harness
        .state
        .custom_harness_store
        .get_by_id(harness.custom_harness_id)
        .await
        .unwrap()
        .expect("harness 应存在");
    assert_eq!(saved.probed_at, Some(7), "load 不应回写快照");
    assert_eq!(
        saved.capabilities.expect("快照").current_model_id.as_deref(),
        Some("old-model")
    );
}

#[tokio::test]
async fn acp_adapter_enforces_workspace_whitelist() {
    require_node();
    let harness = setup_fake_harness(Vec::new()).await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    // 白名单内：可读并回显内容。
    let hello = harness.workspace.join("hello.txt");
    std::fs::write(&hello, "工作区内内容").unwrap();
    let inside = collect_events(
        adapter.clone(),
        run_input(&harness, &format!("READ:{}", hello.display()), None),
    )
    .await;
    let inside_final = final_text(&inside).expect("白名单内读取应有 Final");
    assert!(
        inside_final.contains("READ_OK:工作区内内容"),
        "白名单内读取失败：{inside_final}"
    );

    // 白名单外：适配器拒绝，fake agent 把拒绝原因写进回复。
    let outside = harness.dir.path().join("outside.txt");
    std::fs::write(&outside, "机密").unwrap();
    let escaped = collect_events(
        adapter.clone(),
        run_input(&harness, &format!("READ:{}", outside.display()), None),
    )
    .await;
    let escaped_final =
        final_text(&escaped).expect("越界读取也应有 Final（fake agent 回显拒绝原因）");
    assert!(
        escaped_final.contains("READ_FAIL:"),
        "越界读取未被拒绝：{escaped_final}"
    );
    assert!(
        escaped_final.contains("超出工作区白名单"),
        "拒绝原因应指明白名单：{escaped_final}"
    );
    assert!(
        !escaped_final.contains("机密"),
        "越界内容不应被读取：{escaped_final}"
    );

    // 写路径：白名单内成功、越界被拒且文件未产生。
    let inside_target = harness.workspace.join("inside-write.txt");
    let inside_write = collect_events(
        adapter.clone(),
        run_input(
            &harness,
            &format!("WRITE:{}::工作区写入", inside_target.display()),
            None,
        ),
    )
    .await;
    assert!(
        final_text(&inside_write)
            .expect("白名单内写入应有 Final")
            .contains("WRITE_OK"),
        "白名单内写入失败：{inside_write:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&inside_target).unwrap(),
        "工作区写入"
    );

    let outside_target = harness.dir.path().join("outside-write.txt");
    let outside_write = collect_events(
        adapter.clone(),
        run_input(
            &harness,
            &format!("WRITE:{}::机密", outside_target.display()),
            None,
        ),
    )
    .await;
    let outside_final = final_text(&outside_write).expect("越界写入应有 Final");
    assert!(
        outside_final.contains("WRITE_FAIL:"),
        "越界写入未被拒绝：{outside_final}"
    );
    assert!(!outside_target.exists(), "越界写入不应产生文件");

    // 中间目录缺失的新文件：写入应落在白名单内完整路径（父目录回退不丢层级）。
    let nested = harness.workspace.join("newdir").join("nested.txt");
    let nested_write = collect_events(
        adapter.clone(),
        run_input(&harness, &format!("WRITE:{}::嵌套", nested.display()), None),
    )
    .await;
    assert!(
        final_text(&nested_write)
            .expect("嵌套写入应有 Final")
            .contains("WRITE_OK"),
        "嵌套新路径写入失败：{nested_write:?}"
    );
    assert_eq!(std::fs::read_to_string(&nested).unwrap(), "嵌套");

    // 悬空符号链接：目标不存在，任何层级的符号链接都必须被拒绝。
    let link = harness.workspace.join("dangling.link");
    #[cfg(windows)]
    let create_link =
        std::os::windows::fs::symlink_file(harness.dir.path().join("no-such-target"), &link);
    #[cfg(unix)]
    let create_link = std::os::unix::fs::symlink(harness.dir.path().join("no-such-target"), &link);
    match create_link {
        Ok(()) => {
            let escape = collect_events(
                adapter,
                run_input(&harness, &format!("WRITE:{}::越权", link.display()), None),
            )
            .await;
            let escape_final = final_text(&escape).expect("悬空链接写入应有 Final");
            assert!(
                escape_final.contains("WRITE_FAIL:"),
                "悬空符号链接未被拒绝：{escape_final}"
            );
            assert!(
                !harness.dir.path().join("no-such-target").exists(),
                "悬空符号链接不应被写入"
            );
        }
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            // 无符号链接特权的环境跳过该负例；创建成功路径已由白名单测试覆盖。
            eprintln!("skipped dangling symlink case: {error}");
        }
        Err(error) => panic!("创建悬空符号链接失败：{error}"),
    }
}

#[tokio::test]
async fn acp_adapter_resumes_session_when_reuse_enabled() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let storage_dir = harness.dir.path().join("session-storage");
    std::fs::create_dir_all(&storage_dir).unwrap();

    // 第一次运行：建立会话。
    let first = collect_events(adapter.clone(), run_input(&harness, "第一问", None)).await;
    let first_session = first
        .iter()
        .find_map(|event| match event {
            RunEvent::Session(id) => Some(id.clone()),
            _ => None,
        })
        .expect("第一次运行应有会话事件");

    // 第二次运行：携带同一会话 id，fake agent 应收到 session/load。
    let second = collect_events(
        adapter,
        run_input(
            &harness,
            "第二问",
            Some(RunSessionContext {
                harness_session_id: Some(first_session.clone()),
                storage_dir: storage_dir.to_string_lossy().to_string(),
                last_context_message_id: 0,
                system_prompt_hash: None,
            }),
        ),
    )
    .await;
    let second_session = second
        .iter()
        .find_map(|event| match event {
            RunEvent::Session(id) => Some(id.clone()),
            _ => None,
        })
        .expect("第二次运行应有会话事件");
    assert_eq!(second_session, first_session);

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"session/load\""),
        "第二次运行应发出 session/load：{recorded}"
    );
    assert!(
        recorded.contains(&format!("\"sessionId\":\"{first_session}\"")),
        "session/load 应携带第一次的会话 id：{recorded}"
    );

    // 首轮 session/new 必须携带 cwd、mcpServers；additionalDirectories 为空时
    // SDK 按协议省略字段（schema 明确「省略与空数组等价」），出现时必须是空数组。
    assert!(
        recorded.contains("\"method\":\"session/new\""),
        "首轮应发出 session/new：{recorded}"
    );
    assert!(
        recorded.contains("\"mcpServers\":[]"),
        "session/new 应携带 mcpServers=[]：{recorded}"
    );
    let additional_directories_present = recorded.contains("\"additionalDirectories\":");
    assert!(
        !additional_directories_present || recorded.contains("\"additionalDirectories\":[]"),
        "session/new 的 additionalDirectories 应为空或省略：{recorded}"
    );
    assert!(
        recorded.contains("\"cwd\":"),
        "session/new 应携带 cwd：{recorded}"
    );
}

#[tokio::test]
async fn acp_adapter_uses_native_system_prompt_when_advertised() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--system-prompt".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let storage_dir = harness.dir.path().join("session-storage");
    std::fs::create_dir_all(&storage_dir).unwrap();
    let system_prompt = "你是房间「书房」中的智能体「管家」。\n人设：谨慎、简洁。";

    let first = collect_events(
        adapter.clone(),
        run_input_with_system_prompt(&harness, "第一问", None, Some(system_prompt), false),
    )
    .await;
    let first_session = first
        .iter()
        .find_map(|event| match event {
            RunEvent::Session(id) => Some(id.clone()),
            _ => None,
        })
        .expect("第一次运行应有会话事件");

    let second = collect_events(
        adapter,
        run_input_with_system_prompt(
            &harness,
            "第二问",
            Some(RunSessionContext {
                harness_session_id: Some(first_session),
                storage_dir: storage_dir.to_string_lossy().to_string(),
                last_context_message_id: 0,
                system_prompt_hash: Some("same-hash".to_string()),
            }),
            Some(system_prompt),
            true,
        ),
    )
    .await;

    // 原生通道生效时，user prompt 只有本轮指令，没有身份/人设。
    assert_eq!(final_text(&first).as_deref(), Some("第 1 轮：第一问"));
    assert_eq!(final_text(&second).as_deref(), Some("第 1 轮：第二问"));

    let requests = recorded_requests(&record_file);
    let create = requests
        .iter()
        .find(|request| request["method"] == "session/new")
        .expect("首轮应发出 session/new");
    assert_eq!(
        request_system_prompt_text(create).as_deref(),
        Some(system_prompt)
    );
    let load = requests
        .iter()
        .find(|request| request["method"] == "session/load")
        .expect("复用会话应发出 session/load");
    assert_eq!(
        request_system_prompt_text(load).as_deref(),
        Some(system_prompt)
    );

    let prompts: Vec<String> = requests
        .iter()
        .filter(|request| request["method"] == "session/prompt")
        .map(request_prompt_text)
        .collect();
    assert_eq!(prompts, vec!["第一问".to_string(), "第二问".to_string()]);
}

#[tokio::test]
async fn acp_adapter_falls_back_to_first_prompt_for_system_prompt() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let storage_dir = harness.dir.path().join("session-storage");
    std::fs::create_dir_all(&storage_dir).unwrap();
    let system_prompt = "你是房间「书房」中的智能体「管家」。\n人设：谨慎、简洁。";

    let first = collect_events(
        adapter.clone(),
        run_input_with_system_prompt(&harness, "第一问", None, Some(system_prompt), false),
    )
    .await;
    let first_session = first
        .iter()
        .find_map(|event| match event {
            RunEvent::Session(id) => Some(id.clone()),
            _ => None,
        })
        .expect("第一次运行应有会话事件");

    let second = collect_events(
        adapter,
        run_input_with_system_prompt(
            &harness,
            "第二问",
            Some(RunSessionContext {
                harness_session_id: Some(first_session),
                storage_dir: storage_dir.to_string_lossy().to_string(),
                last_context_message_id: 0,
                system_prompt_hash: Some("same-hash".to_string()),
            }),
            Some(system_prompt),
            true,
        ),
    )
    .await;

    assert_eq!(
        final_text(&first),
        Some(format!("第 1 轮：{system_prompt}\n\n第一问"))
    );
    assert_eq!(final_text(&second).as_deref(), Some("第 1 轮：第二问"));

    let requests = recorded_requests(&record_file);
    assert!(
        requests
            .iter()
            .filter(|request| request["method"] == "session/new"
                || request["method"] == "session/load")
            .all(|request| request_system_prompt_text(request).is_none()),
        "未宣告 systemPrompt 的 agent 不应收到原生字段：{requests:?}"
    );
    let prompts: Vec<String> = requests
        .iter()
        .filter(|request| request["method"] == "session/prompt")
        .map(request_prompt_text)
        .collect();
    assert_eq!(
        prompts,
        vec![
            format!("{system_prompt}\n\n第一问"),
            "第二问".to_string()
        ]
    );
}

#[tokio::test]
async fn acp_adapter_reinjects_system_prompt_when_session_recreated() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--fail-load".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let storage_dir = harness.dir.path().join("session-storage");
    std::fs::create_dir_all(&storage_dir).unwrap();
    let system_prompt = "你是房间「书房」中的智能体「管家」。";

    // delivered=true 说明旧会话已收到过；但加载失败后新会话没有，必须重新并入。
    collect_events(
        adapter,
        run_input_with_system_prompt(
            &harness,
            "新会话",
            Some(RunSessionContext {
                harness_session_id: Some("gone-session".to_string()),
                storage_dir: storage_dir.to_string_lossy().to_string(),
                last_context_message_id: 0,
                system_prompt_hash: Some("same-hash".to_string()),
            }),
            Some(system_prompt),
            true,
        ),
    )
    .await;

    let requests = recorded_requests(&record_file);
    assert!(requests
        .iter()
        .any(|request| request["method"] == "session/new"));
    let prompt = requests
        .iter()
        .find(|request| request["method"] == "session/prompt")
        .map(request_prompt_text)
        .expect("应发出 session/prompt");
    assert_eq!(prompt, format!("{system_prompt}\n\n新会话"));
}

#[tokio::test]
async fn acp_adapter_ignores_session_load_replay() {
    require_node();
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--replay-load".to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let storage_dir = harness.dir.path().join("session-storage");
    std::fs::create_dir_all(&storage_dir).unwrap();

    // 第一次运行建立会话；此时没有 load，不会收到回放。
    let first = collect_events(adapter.clone(), run_input(&harness, "第一问", None)).await;
    let first_session = first
        .iter()
        .find_map(|event| match event {
            RunEvent::Session(id) => Some(id.clone()),
            _ => None,
        })
        .expect("第一次运行应有会话事件");

    // 第二次运行加载同一会话：fake agent 在 load 响应前回放旧文本/思考/工具。
    let second = collect_events(
        adapter,
        run_input(
            &harness,
            "第二问",
            Some(RunSessionContext {
                harness_session_id: Some(first_session.clone()),
                storage_dir: storage_dir.to_string_lossy().to_string(),
                last_context_message_id: 0,
                system_prompt_hash: None,
            }),
        ),
    )
    .await;

    let second_session = second
        .iter()
        .find_map(|event| match event {
            RunEvent::Session(id) => Some(id.clone()),
            _ => None,
        })
        .expect("第二次运行应有会话事件");
    assert_eq!(second_session, first_session);
    assert_eq!(
        second
            .iter()
            .filter(|event| matches!(event, RunEvent::Session(_)))
            .count(),
        1,
        "每次运行只应发出一个 Session 事件：{second:?}"
    );

    let replayed: Vec<&RunEvent> = second
        .iter()
        .filter(|event| match event {
            RunEvent::TextDelta(text) | RunEvent::Reasoning(text) | RunEvent::Final(text) => {
                text.contains("回放")
            }
            RunEvent::ToolStart { name, .. } => name.contains("回放"),
            _ => false,
        })
        .collect();
    assert!(
        replayed.is_empty(),
        "session/load 回放不应进入本轮事件：{replayed:?}"
    );
    assert_eq!(
        final_text(&second).as_deref(),
        Some("第 1 轮：第二问"),
        "Final 只能包含本轮 prompt 的回复：{second:?}"
    );
}

#[tokio::test]
async fn acp_adapter_skips_load_when_agent_lacks_capability() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
        "--no-load-session".to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let storage_dir = harness.dir.path().join("session-storage");
    std::fs::create_dir_all(&storage_dir).unwrap();

    let first = collect_events(adapter.clone(), run_input(&harness, "一", None)).await;
    let session_id = first
        .iter()
        .find_map(|event| match event {
            RunEvent::Session(id) => Some(id.clone()),
            _ => None,
        })
        .expect("第一次运行应有会话事件");

    let second = collect_events(
        adapter,
        run_input(
            &harness,
            "二",
            Some(RunSessionContext {
                harness_session_id: Some(session_id),
                storage_dir: storage_dir.to_string_lossy().to_string(),
                last_context_message_id: 0,
                system_prompt_hash: None,
            }),
        ),
    )
    .await;
    let _ = second;

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        !recorded.contains("\"session/load\""),
        "agent 未宣告 loadSession 时不应发送 session/load：{recorded}"
    );
    assert!(
        recorded.matches("\"session/new\"").count() == 2,
        "两次运行都应新建会话：{recorded}"
    );
}

#[tokio::test]
async fn acp_adapter_reports_missing_custom_harness() {
    require_node();
    let harness = setup_fake_harness(Vec::new()).await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        None,
    ));

    let mut error = None;
    let mut stream = adapter.run(run_input(&harness, "任何输入", None));
    while let Some(item) = stream.next().await {
        if let Err(failure) = item {
            error = Some(failure);
            break;
        }
    }
    let error = error.expect("未绑定定义时应返回错误");
    assert!(error.message.contains("未绑定自定义 ACP agent"));
}

#[tokio::test]
async fn acp_adapter_passes_additional_directories_into_scope() {
    require_node();
    let harness = setup_fake_harness(Vec::new()).await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let extra = harness.dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    std::fs::write(extra.join("extra.txt"), "附加目录内容").unwrap();

    // 附加目录在白名单内：读与写都放行。
    let read = collect_events(
        adapter.clone(),
        run_input_with(
            &harness,
            &format!("READ:{}", extra.join("extra.txt").display()),
            vec![extra.to_string_lossy().to_string()],
            None,
        ),
    )
    .await;
    assert!(
        final_text(&read)
            .expect("附加目录读取应有 Final")
            .contains("READ_OK:附加目录内容"),
        "附加目录读取失败：{read:?}"
    );

    let target = extra.join("written.txt");
    let write = collect_events(
        adapter,
        run_input_with(
            &harness,
            &format!("WRITE:{}::附加写入", target.display()),
            vec![extra.to_string_lossy().to_string()],
            None,
        ),
    )
    .await;
    assert!(
        final_text(&write)
            .expect("附加目录写入应有 Final")
            .contains("WRITE_OK"),
        "附加目录写入失败：{write:?}"
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "附加写入");

    // 线上断言：附加目录必须真的经 session/new 传给 agent（record fixture）。
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("dirs.jsonl");
    let recorded_harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let recorded_adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        recorded_harness.state.custom_harness_store.clone(),
        recorded_harness.state.api_provider_store.clone(),
        Some(recorded_harness.custom_harness_id),
    ));
    let recorded_extra = recorded_harness.dir.path().join("extra-recorded");
    std::fs::create_dir_all(&recorded_extra).unwrap();
    let _ = collect_events(
        recorded_adapter,
        run_input_with(
            &recorded_harness,
            "记录附加目录",
            vec![recorded_extra.to_string_lossy().to_string()],
            None,
        ),
    )
    .await;
    let recorded_wire = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded_wire.contains("\"additionalDirectories\":["),
        "非空附加目录应经 session/new 传入：{recorded_wire}"
    );
    // 线上是 JSON 转义后的路径（反斜杠成对），用 serde 序列化出期望字面量。
    let expected_dir = serde_json::to_string(&recorded_extra.to_string_lossy()).unwrap();
    assert!(
        recorded_wire.contains(&format!("\"additionalDirectories\":[{expected_dir}")),
        "additionalDirectories 应携带附加目录绝对路径：{recorded_wire}"
    );
}

#[tokio::test]
async fn acp_adapter_auto_selects_allow_permission_option() {
    require_node();
    let harness = setup_fake_harness(Vec::new()).await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let events = collect_events(adapter, run_input(&harness, "PERMISSION", None)).await;
    let text = final_text(&events).expect("权限用例应有 Final");
    assert!(
        text.contains("PERM_OK:allow-1"),
        "应自动选择第一个 allow 选项：{text}"
    );
}

#[tokio::test]
async fn acp_adapter_applies_room_permission_mode() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    for (mode, expected) in [
        (RoomPermissionMode::Plan, "plan"),
        (RoomPermissionMode::Auto, "acceptEdits"),
        (RoomPermissionMode::Full, "bypassPermissions"),
    ] {
        let mut input = run_input(&harness, "映射权限模式", None);
        input.permission_mode = Some(mode);
        let events = collect_events(adapter.clone(), input).await;
        assert!(
            final_text(&events).is_some(),
            "权限映射不应中断运行：{events:?}"
        );
        // 每次运行结束就读一次记录，确认本轮目标已发送，而不是只靠全局出现。
        let recorded = std::fs::read_to_string(&record_file).unwrap();
        assert!(
            recorded.contains(&format!("\"modeId\":\"{expected}\"")),
            "本轮未发送权限模式 {expected} 的 set_mode：{recorded}"
        );
    }

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    for expected in ["plan", "acceptEdits", "bypassPermissions"] {
        assert!(
            recorded.contains(&format!("\"modeId\":\"{expected}\"")),
            "缺少权限模式 {expected} 的 set_mode 请求：{recorded}"
        );
    }
    assert_eq!(
        recorded.matches("\"method\":\"session/set_mode\"").count(),
        3,
        "每次运行都应发送一次 set_mode：{recorded}"
    );
}

#[tokio::test]
async fn agent_reasoning_level_overrides_permission_mode() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    // 智能体显式选 plan，房间权限模式 Auto 本应映射 acceptEdits；
    // 显式选择必须优先，且不再发送权限映射请求。
    let mut input = run_input(&harness, "显式模式优先", None);
    input.config = json!({ "reasoningLevel": "plan" }).as_object().cloned();
    input.permission_mode = Some(RoomPermissionMode::Auto);
    let events = collect_events(adapter, input).await;
    assert!(
        final_text(&events).is_some(),
        "显式模式不应中断运行：{events:?}"
    );

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"modeId\":\"plan\""),
        "应发送显式模式 plan 的 set_mode：{recorded}"
    );
    assert!(
        !recorded.contains("\"modeId\":\"acceptEdits\""),
        "显式模式命中后不应再发权限映射请求：{recorded}"
    );
    assert_eq!(
        recorded.matches("\"method\":\"session/set_mode\"").count(),
        1,
        "本轮只应发送一次 set_mode：{recorded}"
    );
}

#[tokio::test]
async fn unknown_reasoning_level_falls_back_to_permission_mode() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    // 未宣告的模式只提示，回落到房间权限模式映射（Plan → plan）。
    let mut input = run_input(&harness, "未知模式回落", None);
    input.config = json!({ "reasoningLevel": "zen" }).as_object().cloned();
    input.permission_mode = Some(RoomPermissionMode::Plan);
    let events = collect_events(adapter, input).await;
    assert!(
        final_text(&events).is_some(),
        "未知模式不应中断运行：{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::Status(text) if text.contains("未宣告模式「zen」")
        )),
        "未知模式应有 Status 说明：{events:?}"
    );

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"modeId\":\"plan\""),
        "未知模式应回落到权限映射 plan：{recorded}"
    );
    assert!(
        !recorded.contains("\"modeId\":\"zen\""),
        "未宣告模式不应发送 set_mode：{recorded}"
    );
}

#[tokio::test]
async fn acp_adapter_applies_agent_model_and_skips_unknown() {
    require_node();

    // 已宣告模型：m2 与 agent 当前 m1 不同，应发送 set_config_option。
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let mut input = run_input(&harness, "切换模型", None);
    input.config = json!({ "model": "m2" }).as_object().cloned();
    let events = collect_events(adapter.clone(), input).await;
    assert!(final_text(&events).is_some(), "模型设置不应中断运行");

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"method\":\"session/set_config_option\""),
        "应发送 set_config_option：{recorded}"
    );
    assert!(
        recorded.contains("\"configId\":\"model\"") && recorded.contains("\"value\":\"m2\""),
        "模型设置应携带 configId 与目标值：{recorded}"
    );

    // 未宣告模型：只发 Status，不发送任何模型设置请求。
    let unknown_dir = tempfile::tempdir().unwrap();
    let unknown_file = unknown_dir.path().join("requests.jsonl");
    let unknown_harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        unknown_file.to_string_lossy().to_string(),
    ])
    .await;
    let unknown_adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        unknown_harness.state.custom_harness_store.clone(),
        unknown_harness.state.api_provider_store.clone(),
        Some(unknown_harness.custom_harness_id),
    ));
    let mut unknown_input = run_input(&unknown_harness, "未知模型", None);
    unknown_input.config = json!({ "model": "m9" }).as_object().cloned();
    let unknown_events = collect_events(unknown_adapter, unknown_input).await;
    assert!(
        unknown_events.iter().any(|event| matches!(
            event,
            RunEvent::Status(text) if text.contains("未宣告模型「m9」")
        )),
        "未知模型应有 Status 说明：{unknown_events:?}"
    );
    let unknown_recorded = std::fs::read_to_string(&unknown_file).unwrap();
    assert!(
        !unknown_recorded.contains("session/set_config_option"),
        "未知模型不应发送设置请求：{unknown_recorded}"
    );
}

/// 桥接供应商模型经注入配置生效，agent 宣告列表不含它属预期：
/// 模型协商未命中宣告值时不得提示「未宣告模型」，但仍尝试下发 configOption。
#[tokio::test]
async fn acp_adapter_bridge_model_skips_unadvertised_warning() {
    require_node();

    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;

    // 桥接检测只看命令 basename 与参数 token：把 node 的绝对路径作为
    // command（与 fake agent 运行方式一致），并在脚本路径之后追加
    // qodercli 包 token（fake agent 忽略多余 argv），即可命中桥接分支，
    // 同时进程仍按 fake agent 脚本运行。
    let node = node_executable();
    harness
        .state
        .custom_harness_store
        .update(
            harness.custom_harness_id,
            moon_server::domain::harness::UpdateCustomHarnessInput {
                command: Some(node),
                args: Some(vec![
                    FAKE_AGENT_SCRIPT.to_string(),
                    "@qoder-ai/qodercli@9.9.9".to_string(),
                    "--mode".to_string(),
                    "record".to_string(),
                    "--record".to_string(),
                    record_file.to_string_lossy().to_string(),
                ]),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let provider = harness
        .state
        .api_provider_store
        .create(
            "Bridge Provider",
            moon_server::domain::provider::ProviderProtocol::Openai,
            "https://provider.example/v1",
            "sk-bridge",
            true,
            &[moon_server::domain::provider::ProviderModel {
                id: "m9".to_string(),
                name: "Bridge Model".to_string(),
                context_window: None,
                reasoning_levels: Vec::new(),
                input_types: vec!["text".to_string()],
            }],
        )
        .await
        .unwrap();

    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    // 桥接路径：绑定供应商 + 选定其模型（m9 不在 fake agent 宣告的 m1/m2 里）。
    let mut input = run_input(&harness, "桥接模型", None);
    input.config = json!({ "apiProviderId": provider.id, "model": "m9" }).as_object().cloned();
    let events = collect_events(adapter, input).await;
    assert!(
        final_text(&events).is_some(),
        "桥接模型运行不应中断：{events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            RunEvent::Status(text) if text.contains("未宣告模型")
        )),
        "桥接模型不得产生未宣告提示：{events:?}"
    );
}

fn run_input_with(
    harness: &TestHarness,
    prompt: &str,
    additional_directories: Vec<String>,
    session: Option<RunSessionContext>,
) -> RunInput {
    let mut input = run_input(harness, prompt, session);
    input.additional_directories = additional_directories;
    input
}

#[tokio::test]
async fn default_factory_builds_acp_adapter_from_registry() {
    require_node();
    // 不注入工厂：直接使用 lib.rs 默认工厂的构造逻辑（注册表 → AcpAdapter）。
    let harness = setup_fake_harness(Vec::new()).await;
    let agent = harness
        .state
        .agent_service
        .create(serde_json::json!({
            "name": "acp-成员",
            "persona": "自定义 ACP 成员",
            "harness": "acp",
            "customHarnessId": harness.custom_harness_id,
        }))
        .await
        .unwrap();
    assert_eq!(agent.harness, moon_server::domain::agent::HarnessKind::Acp);
    assert_eq!(agent.custom_harness_id, Some(harness.custom_harness_id));

    let factory: AdapterFactory = moon_server::adapters::default_adapter_factory(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
    );
    let adapter = factory(&agent).expect("默认工厂应能构造 acp 适配器");
    let events = collect_events(adapter, run_input(&harness, "你好", None)).await;
    let text = final_text(&events).expect("默认工厂链路应有 Final");
    assert!(text.contains("我是自定义 ACP agent"), "实际回复：{text}");
}

#[tokio::test]
async fn acp_adapter_times_out_and_terminates_agent() {
    require_node();
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "hang".to_string(),
        "--pid-file".to_string(),
        "hang-agent.pid".to_string(),
    ])
    .await;
    let pid_path = harness.workspace.join("hang-agent.pid");

    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));
    let mut input = run_input(&harness, "挂起等待", None);
    input.timeout = Some(Duration::from_secs(1));

    let mut stream = adapter.run(input);
    let started = Instant::now();
    let mut failure = None;
    while let Some(item) = stream.next().await {
        if let Err(error) = item {
            failure = Some(error.message);
            break;
        }
    }
    let elapsed = started.elapsed();

    assert!(
        failure
            .as_deref()
            .is_some_and(|message| message.contains("运行超过")),
        "应返回超时错误：{failure:?}"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "超时应在 5 秒内生效：{elapsed:?}"
    );

    let pid_text = std::fs::read_to_string(&pid_path)
        .unwrap_or_else(|error| panic!("读取 PID 文件失败：{error}"));
    let pid: u32 = pid_text.trim().parse().expect("PID 文件应是数字");
    assert!(
        wait_for_process_exit(pid, Duration::from_secs(3)),
        "超时后 fake agent 进程仍然存活：pid={pid}"
    );
}

async fn stored_harness(harness: &TestHarness) -> CustomHarness {
    harness
        .state
        .custom_harness_store
        .get_by_id(harness.custom_harness_id)
        .await
        .unwrap()
        .expect("注册表条目应存在")
}

/// 探测只做 initialize + session/new，不发 prompt（AC-002 probe 语义）。
#[tokio::test]
async fn acp_probe_sends_only_initialize_and_session_new() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("probe.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let custom = stored_harness(&harness).await;

    let capabilities = probe_capabilities(
        &custom,
        &harness.workspace.to_string_lossy(),
        Duration::from_secs(15),
    )
    .await
    .expect("record 模式探测应成功");

    assert_eq!(capabilities.modes.len(), 4, "应解析到 fake 自报的模式");
    assert_eq!(capabilities.current_model_id.as_deref(), Some("m1"));
    assert!(capabilities.load_session, "fake 默认宣告 loadSession");
    assert!(
        !capabilities.native_system_prompt,
        "未传 --system-prompt 时不应宣告原生系统提示"
    );

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"method\":\"initialize\"")
            && recorded.contains("\"method\":\"session/new\""),
        "探测应发出 initialize 与 session/new：{recorded}"
    );
    assert!(
        !recorded.contains("\"method\":\"session/prompt\""),
        "探测不应发送 prompt：{recorded}"
    );
}

/// 探测快照必须保存 initialize 宣告，而不是沿用默认值。
#[tokio::test]
async fn acp_probe_records_system_prompt_and_load_session_declarations() {
    require_node();
    let harness = setup_fake_harness(vec![
        "--system-prompt".to_string(),
        "--no-load-session".to_string(),
    ])
    .await;
    let custom = stored_harness(&harness).await;

    let capabilities = probe_capabilities(
        &custom,
        &harness.workspace.to_string_lossy(),
        Duration::from_secs(15),
    )
    .await
    .expect("宣告原生系统提示的探测应成功");

    assert!(
        !capabilities.load_session,
        "假 agent 用 --no-load-session 明确关闭了 loadSession"
    );
    assert!(
        capabilities.native_system_prompt,
        "假 agent 用 --system-prompt 宣告了原生系统提示"
    );
}

/// 探测超时必须终止 agent 进程树。
#[tokio::test]
async fn acp_probe_times_out_and_terminates_agent() {
    require_node();
    let harness = setup_fake_harness(vec![
        "--hang-handshake".to_string(),
        "--pid-file".to_string(),
        "probe-hang.pid".to_string(),
    ])
    .await;
    let custom = stored_harness(&harness).await;
    let pid_path = harness.workspace.join("probe-hang.pid");

    // 外层再兜一层超时：若探测自身的超时包裹被误删，表现为明确失败而非挂起。
    let started = Instant::now();
    let outcome = tokio::time::timeout(
        Duration::from_secs(5),
        probe_capabilities(
            &custom,
            &harness.workspace.to_string_lossy(),
            // 留足 fixture 写 PID 文件的余量，避免负载下的窄竞态。
            Duration::from_secs(1),
        ),
    )
    .await
    .expect("探测应按自身超时返回，不应挂满外层上限");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "探测应在内部超时上限附近返回"
    );

    let error = outcome.expect_err("握手挂起时探测应超时");
    assert!(
        error.error.message.contains("能力探测超过"),
        "应返回探测超时错误：{}",
        error.error.message
    );
    let pid_text = std::fs::read_to_string(&pid_path)
        .unwrap_or_else(|error| panic!("读取 PID 文件失败：{error}"));
    let pid: u32 = pid_text.trim().parse().expect("PID 文件应是数字");
    assert!(
        wait_for_process_exit(pid, Duration::from_secs(3)),
        "探测超时后 fake agent 进程仍然存活：pid={pid}"
    );
}

/// session/load 失败必须回退新建会话，运行不中断。
#[tokio::test]
async fn acp_adapter_falls_back_to_new_session_when_load_fails() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
        "--fail-load".to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let first = collect_events(adapter.clone(), run_input(&harness, "第一问", None)).await;
    let first_session = first
        .iter()
        .find_map(|event| match event {
            RunEvent::Session(id) => Some(id.clone()),
            _ => None,
        })
        .expect("第一次运行应有会话事件");

    let second = collect_events(
        adapter,
        run_input(
            &harness,
            "第二问",
            Some(RunSessionContext {
                harness_session_id: Some(first_session.clone()),
                storage_dir: harness
                    .dir
                    .path()
                    .join("storage")
                    .to_string_lossy()
                    .to_string(),
                last_context_message_id: 0,
                system_prompt_hash: None,
            }),
        ),
    )
    .await;
    let second_session = second
        .iter()
        .find_map(|event| match event {
            RunEvent::Session(id) => Some(id.clone()),
            _ => None,
        })
        .expect("回退后仍应有会话事件");
    // 每次运行 spawn 独立 fake 进程、session id 从 1 重新计数，因此回退新建
    // 的 id 与首次相同；「回退为新建」由下面的线上计数证明。
    assert_eq!(
        second_session, first_session,
        "回退新建的会话 id 应来自新的 session/new（计数从 1 起）"
    );
    assert!(
        final_text(&second).is_some(),
        "回退运行不应中断：{second:?}"
    );

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"method\":\"session/load\""),
        "应先尝试 session/load：{recorded}"
    );
    assert_eq!(
        recorded.matches("\"method\":\"session/new\"").count(),
        2,
        "load 失败后第二次运行应回退新建会话：{recorded}"
    );
}

/// 旧式 models 契约走 session/set_model（SDK 未建模，经 raw 通道保持既有行为）。
#[tokio::test]
async fn acp_adapter_uses_set_model_for_legacy_models_contract() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
        "--legacy-models".to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let mut input = run_input(&harness, "切换旧式模型", None);
    input.config = json!({ "model": "m2" }).as_object().cloned();
    let events = collect_events(adapter, input).await;
    assert!(
        final_text(&events).is_some(),
        "旧式模型设置不应中断运行：{events:?}"
    );

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"method\":\"session/set_model\"")
            && recorded.contains("\"modelId\":\"m2\""),
        "旧式 models 应发送 session/set_model：{recorded}"
    );
    assert!(
        !recorded.contains("session/set_config_option"),
        "旧式 models 不应发送 set_config_option：{recorded}"
    );
}

/// 显式会话模式优先于房间权限模式映射，且不触发思考等级下发。
#[tokio::test]
async fn acp_adapter_session_mode_overrides_permission_mode() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let mut input = run_input(&harness, "会话模式优先", None);
    input.config = json!({ "sessionMode": "bypassPermissions" })
        .as_object()
        .cloned();
    input.permission_mode = Some(RoomPermissionMode::Auto);
    let events = collect_events(adapter, input).await;
    assert!(
        final_text(&events).is_some(),
        "会话模式不应中断运行：{events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            RunEvent::Status(text) if text.contains("未宣告会话模式")
        )),
        "有效会话模式命中后不应出现「未宣告会话模式」Status：{events:?}"
    );

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"method\":\"session/set_mode\"")
            && recorded.contains("\"modeId\":\"bypassPermissions\""),
        "应下发显式会话模式：{recorded}"
    );
    assert!(
        !recorded.contains("\"modeId\":\"acceptEdits\""),
        "显式会话模式命中后不应再发权限映射：{recorded}"
    );
    assert_eq!(
        recorded.matches("\"method\":\"session/set_mode\"").count(),
        1,
        "本轮只应发送一次 set_mode：{recorded}"
    );
    assert!(
        !recorded.contains("session/set_config_option"),
        "未设置思考等级时不应发送 set_config_option：{recorded}"
    );
}

/// 未宣告的会话模式只提示并回落房间权限映射。
#[tokio::test]
async fn acp_adapter_unknown_session_mode_falls_back() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let mut input = run_input(&harness, "未知会话模式回落", None);
    input.config = json!({ "sessionMode": "zen2" }).as_object().cloned();
    input.permission_mode = Some(RoomPermissionMode::Plan);
    let events = collect_events(adapter, input).await;
    assert!(
        final_text(&events).is_some(),
        "未知会话模式不应中断运行：{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::Status(text) if text.contains("未宣告会话模式「zen2」")
        )),
        "未知会话模式应有 Status 说明：{events:?}"
    );

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"modeId\":\"plan\""),
        "未知会话模式应回落到权限映射 plan：{recorded}"
    );
    assert!(
        !recorded.contains("\"modeId\":\"zen2\""),
        "未宣告会话模式不应发送 set_mode：{recorded}"
    );
}

/// reasoningLevel 命中思考类 configOption 时经 set_config_option 下发。
#[tokio::test]
async fn acp_adapter_reasoning_level_applies_to_thinking_option() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let mut input = run_input(&harness, "思考等级", None);
    input.config = json!({ "reasoningLevel": "high" }).as_object().cloned();
    let events = collect_events(adapter, input).await;
    assert!(
        final_text(&events).is_some(),
        "思考等级设置不应中断运行：{events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            RunEvent::Status(text) if text.contains("未宣告模式")
        )),
        "思考等级命中思考选项后不应出现「未宣告模式」Status：{events:?}"
    );

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"configId\":\"reasoning_effort\"")
            && recorded.contains("\"value\":\"high\""),
        "思考等级应经 set_config_option 下发：{recorded}"
    );
    assert!(
        !recorded.contains("\"method\":\"session/set_mode\""),
        "思考等级不是模式，不应发送 set_mode：{recorded}"
    );
}

/// effort + thought_level 宣告形态（Claude Code ACP 新版）同样命中思考选项。
#[tokio::test]
async fn acp_adapter_effort_option_applies_reasoning_level() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
        "--effort-option".to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let mut input = run_input(&harness, "effort 思考等级", None);
    input.config = json!({ "reasoningLevel": "high" }).as_object().cloned();
    let events = collect_events(adapter, input).await;
    assert!(
        final_text(&events).is_some(),
        "effort 思考等级设置不应中断运行：{events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            RunEvent::Status(text) if text.contains("未宣告模式")
        )),
        "effort 命中思考选项后不应出现「未宣告模式」Status：{events:?}"
    );

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"configId\":\"effort\"")
            && recorded.contains("\"value\":\"high\""),
        "effort 应经 set_config_option 下发：{recorded}"
    );
    assert!(
        !recorded.contains("\"method\":\"session/set_mode\""),
        "effort 不是模式，不应发送 set_mode：{recorded}"
    );
}

/// 会话模式与思考等级相互独立：两条偏好都下发。
#[tokio::test]
async fn acp_adapter_session_mode_and_thinking_apply_independently() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let mut input = run_input(&harness, "会话模式与思考等级并存", None);
    input.config = json!({ "sessionMode": "plan", "reasoningLevel": "high" })
        .as_object()
        .cloned();
    let events = collect_events(adapter, input).await;
    assert!(
        final_text(&events).is_some(),
        "并存偏好不应中断运行：{events:?}"
    );

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert!(
        recorded.contains("\"modeId\":\"plan\""),
        "会话模式应下发 set_mode：{recorded}"
    );
    assert!(
        recorded.contains("\"configId\":\"reasoning_effort\"")
            && recorded.contains("\"value\":\"high\""),
        "思考等级应下发 set_config_option：{recorded}"
    );
}

/// 三级优先链互斥：sessionMode 与旧 reasoningLevel 同为 mode id 时，
/// 只发显式 sessionMode，旧 reasoningLevel 不再覆盖。
#[tokio::test]
async fn acp_adapter_session_mode_wins_over_legacy_reasoning_mode() {
    require_node();
    let record_dir = tempfile::tempdir().unwrap();
    let record_file = record_dir.path().join("requests.jsonl");
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "record".to_string(),
        "--record".to_string(),
        record_file.to_string_lossy().to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let mut input = run_input(&harness, "显式会话模式优先于旧字段", None);
    input.config = json!({ "sessionMode": "plan", "reasoningLevel": "acceptEdits" })
        .as_object()
        .cloned();
    input.permission_mode = Some(RoomPermissionMode::Auto);
    let events = collect_events(adapter, input).await;
    assert!(
        final_text(&events).is_some(),
        "并存模式偏好不应中断运行：{events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            RunEvent::Status(text) if text.contains("未宣告")
        )),
        "两个偏好都命中时不应出现任何「未宣告」Status：{events:?}"
    );

    let recorded = std::fs::read_to_string(&record_file).unwrap();
    assert_eq!(
        recorded.matches("\"method\":\"session/set_mode\"").count(),
        1,
        "只应发送一次 set_mode：{recorded}"
    );
    assert!(
        recorded.contains("\"modeId\":\"plan\""),
        "显式 sessionMode 应胜出：{recorded}"
    );
    assert!(
        !recorded.contains("\"modeId\":\"acceptEdits\""),
        "旧 reasoningLevel 不应覆盖显式 sessionMode：{recorded}"
    );
}

fn wait_for_process_exit(pid: u32, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if !process_exists(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn process_exists(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output();
        match output {
            Ok(output) => String::from_utf8_lossy(&output.stdout).contains(&pid.to_string()),
            Err(_) => false,
        }
    }
    #[cfg(unix)]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
}

/// 预检失败：命令不存在时秒级返回可操作原因并落库（不启动 agent 协议流程）。
#[tokio::test]
async fn acp_probe_preflight_failure_persists_error() {
    let harness = setup_fake_harness(Vec::new()).await;
    // 把命令改成 PATH 上必然不存在的名称：预检直接失败。
    harness
        .state
        .custom_harness_store
        .update(
            harness.custom_harness_id,
            UpdateCustomHarnessInput {
                command: Some("moon-not-installed-agent".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let error = harness
        .state
        .custom_harness_service
        .probe(harness.custom_harness_id, None)
        .await
        .expect_err("预检失败应返回错误");

    assert!(
        error.message.contains("找不到命令"),
        "应包含可操作的原因：{}",
        error.message
    );
    let stored = harness
        .state
        .custom_harness_store
        .get_by_id(harness.custom_harness_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.probe_error.as_deref(),
        Some(error.message.as_str()),
        "预检失败原因应落库"
    );
    assert!(stored.probe_failed_at.is_some());
    assert!(stored.capabilities.is_none(), "不应产生能力快照");
}

/// 探测失败落库 → 修复命令后再探测 → 失败标记清空且能力快照生效。
#[tokio::test]
async fn acp_probe_failure_persists_then_success_clears() {
    require_node();
    let harness = setup_fake_harness(vec!["--hang-handshake".to_string()]).await;
    // 先探测：握手挂起触发超时（钳制下界 1 秒），失败应落库。
    let error = harness
        .state
        .custom_harness_service
        .probe(harness.custom_harness_id, Some(1))
        .await
        .expect_err("握手挂起时应超时失败");
    assert!(
        error.message.contains("能力探测超过"),
        "应返回探测超时错误：{}",
        error.message
    );
    let failed = harness
        .state
        .custom_harness_store
        .get_by_id(harness.custom_harness_id)
        .await
        .unwrap()
        .unwrap();
    assert!(failed.probe_error.is_some());
    assert!(failed.probe_failed_at.is_some());

    // 修复命令后重新探测：成功清空失败标记，能力快照生效。
    harness
        .state
        .custom_harness_store
        .update(
            harness.custom_harness_id,
            UpdateCustomHarnessInput {
                args: Some(vec![FAKE_AGENT_SCRIPT.to_string()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let response = harness
        .state
        .custom_harness_service
        .probe(harness.custom_harness_id, None)
        .await
        .expect("修复后探测应成功");
    assert!(!response.models.is_empty(), "fake agent 应自报模型");

    let stored = harness
        .state
        .custom_harness_store
        .get_by_id(harness.custom_harness_id)
        .await
        .unwrap()
        .unwrap();
    assert!(stored.capabilities.is_some());
    assert!(stored.probe_error.is_none(), "成功后失败标记应清空");
    assert!(stored.probe_failed_at.is_none());
}

/// 供应商注入：绑定后 BASE_URL 覆盖手填同名词；未绑定时手填值原样保留。
#[tokio::test]
async fn acp_provider_injection_overrides_hand_written_env() {
    require_node();
    let harness = setup_fake_harness(vec![
        "--echo-env".to_string(),
        "ANTHROPIC_BASE_URL".to_string(),
    ])
    .await;

    // 手填同名词：未绑供应商时应原样进入子进程 env。
    let mut hand_written = BTreeMap::new();
    hand_written.insert(
        "ANTHROPIC_BASE_URL".to_string(),
        "https://handwritten.example".to_string(),
    );
    harness
        .state
        .custom_harness_store
        .update(
            harness.custom_harness_id,
            UpdateCustomHarnessInput {
                env: Some(hand_written),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let provider = harness
        .state
        .api_provider_store
        .create(
            "DeepSeek",
            moon_server::domain::provider::ProviderProtocol::Anthropic,
            "https://provider.example/anthropic",
            "sk-provider",
            true,
            &[],
        )
        .await
        .unwrap();

    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    // 绑定供应商：注入值覆盖手填。
    let mut config: moon_server::domain::agent::ModelConfig = serde_json::from_value(json!({
        "apiProviderId": provider.id
    }))
    .unwrap();
    let bound_input = RunInput {
        config: Some(config.clone()),
        ..run_input(&harness, "ECHO", None)
    };
    let bound_text = final_text(&collect_events(adapter.clone(), bound_input).await)
        .expect("绑定供应商的运行应有最终文本");
    assert!(
        bound_text.contains("ENV[ANTHROPIC_BASE_URL]=https://provider.example/anthropic"),
        "注入值应覆盖手填：{bound_text}"
    );
    assert!(
        !bound_text.contains("handwritten.example"),
        "手填同名词不应残留"
    );

    // 未绑定（config 无 apiProviderId）：手填值原样保留。
    config.remove("apiProviderId");
    let unbound_input = RunInput {
        config: Some(config),
        ..run_input(&harness, "ECHO", None)
    };
    let unbound_text = final_text(&collect_events(adapter, unbound_input).await)
        .expect("未绑定供应商的运行应有最终文本");
    assert!(
        unbound_text.contains("ENV[ANTHROPIC_BASE_URL]=https://handwritten.example"),
        "未绑定时手填 env 应原样保留：{unbound_text}"
    );
}

/// 供应商失效（不存在 / 已停用）时运行失败且错误可读，不 spawn。
#[tokio::test]
async fn acp_provider_missing_or_disabled_fails_readable() {
    require_node();
    let harness = setup_fake_harness(vec![
        "--echo-env".to_string(),
        "ANTHROPIC_BASE_URL".to_string(),
    ])
    .await;

    let disabled = harness
        .state
        .api_provider_store
        .create(
            "停用的供应商",
            moon_server::domain::provider::ProviderProtocol::Anthropic,
            "https://disabled.example",
            "key",
            false,
            &[],
        )
        .await
        .unwrap();

    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let run_with_provider = |provider_id: i64| {
        let adapter = adapter.clone();
        let harness_ref = &harness;
        async move {
            let config: moon_server::domain::agent::ModelConfig =
                serde_json::from_value(json!({ "apiProviderId": provider_id })).unwrap();
            let input = RunInput {
                config: Some(config),
                ..run_input(harness_ref, "ECHO", None)
            };
            let mut events = Vec::new();
            let mut stream = adapter.run(input);
            while let Some(item) = stream.next().await {
                events.push(item);
            }
            events
        }
    };

    // 不存在的供应商：错误可读。
    let missing_events = run_with_provider(999_999).await;
    let missing_error = missing_events
        .iter()
        .find_map(|item| item.as_ref().err())
        .expect("不存在的供应商应产生错误");
    assert!(
        missing_error.message.contains("模型供应商不存在"),
        "错误应可读：{missing_error:?}"
    );

    // 已停用供应商：错误可读且提及停用。
    let disabled_events = run_with_provider(disabled.id).await;
    let disabled_error = disabled_events
        .iter()
        .find_map(|item| item.as_ref().err())
        .expect("停用供应商应产生错误");
    assert!(
        disabled_error.message.contains("已停用"),
        "错误应提及停用：{disabled_error:?}"
    );
    // fake agent 未被 spawn：不应有任何 Final 文本。
    assert!(
        disabled_events
            .iter()
            .all(|item| !matches!(item, Ok(RunEvent::Final(_)))),
        "停用供应商不应启动 agent"
    );
}

/// 编排链路 + openai 协议：经真实默认工厂构造适配器，
/// agent.model_config 的 apiProviderId 透传 RunInput.config 后按 openai 映射注入。
#[tokio::test]
async fn acp_provider_openai_injection_via_default_factory() {
    require_node();
    let harness = setup_fake_harness(vec![
        "--echo-env".to_string(),
        "OPENAI_BASE_URL".to_string(),
    ])
    .await;
    let provider = harness
        .state
        .api_provider_store
        .create(
            "OpenAI 兼容冒烟",
            moon_server::domain::provider::ProviderProtocol::Openai,
            "https://openai.example/v1",
            "sk-openai",
            true,
            &[],
        )
        .await
        .unwrap();
    let agent = moon_server::domain::agent::Agent {
        id: 91,
        name: "openai-bound".to_string(),
        persona: "复核冒烟".to_string(),
        harness: moon_server::domain::agent::HarnessKind::Acp,
        model_config: Some(
            serde_json::from_value(json!({
                "apiProviderId": provider.id,
                "model": "gpt-x"
            }))
            .unwrap(),
        ),
        builtin_role: None,
        custom_harness_id: Some(harness.custom_harness_id),
        workspace_dir: None,
        skills: None,
        status: moon_server::domain::agent::AgentStatus::Active,
        created_at: 1,
    };
    let factory = moon_server::adapters::default_adapter_factory(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
    );
    let adapter = factory(&agent).expect("默认工厂应能构造 acp 适配器");
    let input = RunInput {
        config: agent.model_config.clone(),
        ..run_input(&harness, "ECHO", None)
    };
    let text =
        final_text(&collect_events(adapter, input).await).expect("经默认工厂的运行应有最终文本");
    assert!(
        text.contains("ENV[OPENAI_BASE_URL]=https://openai.example/v1"),
        "openai 协议应注入 OPENAI_BASE_URL：{text}"
    );
}

#[tokio::test]
async fn acp_empty_reply_includes_stderr_tail() {
    require_node();
    let harness = setup_fake_harness(vec![
        "--mode".to_string(),
        "empty-stderr".to_string(),
    ])
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let mut stream = adapter.run(run_input(&harness, "你好", None));
    let mut error = None;
    while let Some(item) = stream.next().await {
        if let Err(failure) = item {
            error = Some(failure);
            break;
        }
    }

    let error = error.expect("空回复应产生运行错误");
    assert!(
        error.message.contains("fake stderr detail"),
        "应附带 stderr 尾部：{}",
        error.message
    );
}

#[tokio::test]
async fn acp_empty_reply_surfaces_kimi_upstream_error() {
    require_node();
    let kimi_home = tempfile::tempdir().unwrap();
    let mut env = BTreeMap::new();
    env.insert(
        "KIMI_CODE_HOME".to_string(),
        kimi_home.path().to_string_lossy().to_string(),
    );
    // `--profile kimi-code` 仅用于按命令参数识别 Kimi bridge kind。
    let harness = setup_fake_harness_env(
        vec![
            "--mode".to_string(),
            "empty-fail".to_string(),
            "--profile".to_string(),
            "kimi-code".to_string(),
        ],
        env,
    )
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let mut stream = adapter.run(run_input(&harness, "你好", None));
    let mut events = Vec::new();
    let mut error = None;
    while let Some(item) = stream.next().await {
        match item {
            Ok(event) => events.push(event),
            Err(failure) => {
                error = Some(failure);
                break;
            }
        }
    }

    let error = error.expect("空回复应产生运行错误");
    assert!(
        error.message.contains("upstream boom"),
        "应透传上游错误原文：{}",
        error.message
    );
    assert!(
        error.message.contains("HTTP 400"),
        "应透传上游 HTTP 状态：{}",
        error.message
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, RunEvent::Final(_))),
        "空回复不应产生 Final 事件"
    );
}

#[tokio::test]
async fn acp_kimi_background_notification_turn_continues_after_end_turn() {
    require_node();
    let kimi_home = tempfile::tempdir().unwrap();
    let mut env = BTreeMap::new();
    env.insert(
        "KIMI_CODE_HOME".to_string(),
        kimi_home.path().to_string_lossy().to_string(),
    );
    env.insert(
        "MOON_ACP_CONTINUATION_GRACE_MS".to_string(),
        "1000".to_string(),
    );
    env.insert(
        "MOON_ACP_CONTINUATION_QUIET_MS".to_string(),
        "300".to_string(),
    );
    // `--profile kimi-code` 仅用于按命令参数识别 Kimi bridge kind。
    let harness = setup_fake_harness_env(
        vec![
            "--mode".to_string(),
            "kimi-background".to_string(),
            "--profile".to_string(),
            "kimi-code".to_string(),
            "--background-delay-ms".to_string(),
            "30".to_string(),
        ],
        env,
    )
    .await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));

    let started = Instant::now();
    let mut stream = adapter.run(run_input(&harness, "帮我扫描磁盘", None));
    let mut events = Vec::new();
    let mut error = None;
    while let Some(item) = stream.next().await {
        match item {
            Ok(event) => events.push(event),
            Err(failure) => {
                error = Some(failure);
                break;
            }
        }
    }
    assert!(error.is_none(), "续跑通知轮不应提前失败：{error:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "应使用 harness env 覆盖的静默阈值，实际耗时 {:?}",
        started.elapsed()
    );

    let final_text = final_text(&events).expect("应有 Final 事件");
    for expected in ["先扫描目录", "整理完成：", "最终结论：共 42MB"] {
        assert!(
            final_text.contains(expected),
            "Final 应合并首轮进度与续跑文本（缺少 {expected}）：{final_text}"
        );
    }
    let streamed: String = events
        .iter()
        .filter_map(|event| match event {
            RunEvent::TextDelta(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(streamed, final_text, "文本增量拼接应与 Final 一致");
    assert!(
        events
            .iter()
            .any(|event| matches!(event, RunEvent::Reasoning(text) if text == "整理扫描结果")),
        "缺少续跑思考事件：{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::ToolStart {
                tool_call_id,
                name,
                input,
            } if tool_call_id == "call-bg-2"
                && name == "读取报告"
                && input["file_path"] == "/tmp/report.txt"
                && input["kind"] == "read"
                && input["status"] == "in_progress"
        )),
        "缺少带 rawInput 的续跑工具开始事件：{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::ToolEnd {
                tool_call_id: Some(id),
                ok: true,
                detail,
                ..
            } if id == "call-bg-2" && detail == "报告正文"
        )),
        "续跑工具结果应提取可读文本：{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            RunEvent::ToolEnd {
                tool_call_id: Some(id),
                detail,
                ..
            } if id == "call-bg-1" && detail == "扫描完成：42MB"
        )),
        "首轮工具结果应提取可读文本：{events:?}"
    );
}

async fn run_fake_harness(
    extra_args: Vec<String>,
    env: BTreeMap<String, String>,
) -> (Vec<RunEvent>, Option<String>, Duration) {
    let harness = setup_fake_harness_env(extra_args, env).await;
    let adapter: Arc<dyn HarnessAdapter> = Arc::new(AcpAdapter::new(
        harness.state.custom_harness_store.clone(),
        harness.state.api_provider_store.clone(),
        Some(harness.custom_harness_id),
    ));
    let started = Instant::now();
    let mut stream = adapter.run(run_input(&harness, "帮我扫描磁盘", None));
    let mut events = Vec::new();
    let mut error = None;
    while let Some(item) = stream.next().await {
        match item {
            Ok(event) => events.push(event),
            Err(failure) => {
                error = Some(failure.message);
                break;
            }
        }
    }
    (events, error, started.elapsed())
}

fn kimi_continuation_env(kimi_home: &std::path::Path, grace_ms: &str, quiet_ms: &str) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "KIMI_CODE_HOME".to_string(),
        kimi_home.to_string_lossy().to_string(),
    );
    env.insert(
        "MOON_ACP_CONTINUATION_GRACE_MS".to_string(),
        grace_ms.to_string(),
    );
    env.insert(
        "MOON_ACP_CONTINUATION_QUIET_MS".to_string(),
        quiet_ms.to_string(),
    );
    env
}

fn streamed_text(events: &[RunEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            RunEvent::TextDelta(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn acp_kimi_silent_first_turn_continuation_produces_reply() {
    require_node();
    let kimi_home = tempfile::tempdir().unwrap();
    let env = kimi_continuation_env(kimi_home.path(), "1000", "300");
    let (events, error, elapsed) = run_fake_harness(
        vec![
            "--mode".to_string(),
            "kimi-background".to_string(),
            "--profile".to_string(),
            "kimi-code".to_string(),
            "--silent-first-turn".to_string(),
            "--background-delay-ms".to_string(),
            "30".to_string(),
        ],
        env,
    )
    .await;
    assert!(
        error.is_none(),
        "首轮只有工具活动时，续跑文本应避免空回复失败：{error:?}"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "续跑应在阈值内完成，实际耗时 {elapsed:?}"
    );
    let final_text = final_text(&events).expect("续跑后应有 Final 事件");
    assert_eq!(
        final_text, "整理完成：最终结论：共 42MB",
        "Final 应只包含续跑文本"
    );
    assert_eq!(
        streamed_text(&events),
        final_text,
        "文本增量拼接应与 Final 一致"
    );
    assert!(
        !streamed_text(&events).contains("先扫描目录"),
        "静默首轮不应出现首轮文本：{events:?}"
    );
}

#[tokio::test]
async fn acp_kimi_grace_override_skips_late_continuation() {
    require_node();
    let kimi_home = tempfile::tempdir().unwrap();
    let env = kimi_continuation_env(kimi_home.path(), "100", "300");
    let (events, error, elapsed) = run_fake_harness(
        vec![
            "--mode".to_string(),
            "kimi-background".to_string(),
            "--profile".to_string(),
            "kimi-code".to_string(),
            "--background-delay-ms".to_string(),
            "600".to_string(),
        ],
        env,
    )
    .await;
    assert!(error.is_none(), "grace 超时应正常结束：{error:?}");
    let final_text = final_text(&events).expect("首轮文本应产生 Final");
    assert_eq!(
        final_text, "先扫描目录",
        "grace 超时后不应合并迟到的通知轮文本"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "应使用 harness env 覆盖的 grace 阈值快速结束，实际耗时 {elapsed:?}"
    );
}

#[tokio::test]
async fn acp_non_kimi_does_not_wait_for_background_notification() {
    require_node();
    let (events, error, elapsed) = run_fake_harness(
        vec![
            "--mode".to_string(),
            "kimi-background".to_string(),
            "--background-delay-ms".to_string(),
            "500".to_string(),
        ],
        BTreeMap::new(),
    )
    .await;
    assert!(error.is_none(), "非 Kimi 运行应正常结束：{error:?}");
    let final_text = final_text(&events).expect("首轮文本应产生 Final");
    assert_eq!(final_text, "先扫描目录", "非 Kimi 不等待后台通知轮");
    assert!(
        elapsed < Duration::from_secs(3),
        "非 Kimi 不应等待默认续跑阈值，实际耗时 {elapsed:?}"
    );
}
