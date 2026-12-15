//! 帧录制集成测试：三条传输路径把协议帧写成统一 NDJSON。
//!
//! 环境变量是进程级共享状态，两个用例都串行执行；录制测试里三条路径共用
//! 一个录制目录，用文件名的 tag 前缀区分（`acp-*`、`zcode-app-server-*`、`codex-*`）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::StreamExt;
use moon_server::adapters::frame_recording::{FrameRecorder, RecordingReader, RecordingWriter};
use moon_server::adapters::zcode::ZcodeAdapter;
use moon_server::adapters::{AcpAdapter, CodexAdapter, HarnessAdapter};
use moon_server::db::Db;
use moon_server::domain::harness::CreateCustomHarnessInput;
use moon_server::domain::room::RoomPermissionMode;
use moon_server::domain::run_event::RunInput;
use moon_server::domain::session::RunSessionContext;
use moon_server::{AppState, AppStateOptions};
use serde_json::{json, Value};

const FAKE_AGENT_SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/acp_fake_agent.mjs"
);

/// 本次录制专用提示：并发用例可能在同一录制目录留下其他 `acp-*` 文件，
/// 用它唯一定位本用例自身那次运行的录制文件。
const ACP_RECORD_PROMPT: &str = "帧录制测试-唯一提示";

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

    fn unset(key: &'static str) -> Self {
        let guard = crate::common::env_lock();
        let previous = std::env::var_os(key);
        std::env::remove_var(key);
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

/// fake agent 依赖 node；缺失时给出可操作的失败说明。
fn require_node() {
    let ok = std::process::Command::new("node")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    assert!(ok, "集成测试需要 PATH 中可用的 node 来运行 fake ACP agent");
}

fn model_config(value: Value) -> Option<moon_server::domain::agent::ModelConfig> {
    value.as_object().cloned()
}

/// 从录制目录读出某个 tag 的全部帧；文件名形如 `<tag>-<毫秒>-<pid>-<序号>.jsonl`。
fn read_tag_files(dir: &Path, tag: &str) -> Vec<Vec<RecordedFrame>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("录制目录应存在")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| file_matches_tag(path, tag))
        .collect();
    files.sort();
    assert!(
        !files.is_empty(),
        "没有找到 tag={tag} 的录制文件：{:?}",
        std::fs::read_dir(dir)
            .map(|entries| entries
                .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
                .collect::<Vec<_>>())
            .unwrap_or_default()
    );

    files
        .into_iter()
        .map(|file| {
            let mut frames = Vec::new();
            let text = std::fs::read_to_string(&file).expect("录制文件应为 UTF-8");
            for line in text.lines().filter(|line| !line.trim().is_empty()) {
                let value: Value = serde_json::from_str(line)
                    .unwrap_or_else(|error| panic!("{} 中不是合法 JSON：{error}", file.display()));
                frames.push(RecordedFrame {
                    seq: value["seq"].as_u64().expect("每行应有 seq"),
                    dir: value["dir"]
                        .as_str()
                        .unwrap_or_else(|| panic!("{} 中缺少 dir", file.display()))
                        .to_string(),
                    frame: value["frame"].clone(),
                });
            }
            frames
        })
        .collect()
}

fn read_tag(dir: &Path, tag: &str) -> Vec<RecordedFrame> {
    read_tag_files(dir, tag).into_iter().flatten().collect()
}

/// 文件中的 `session/prompt` 是否携带指定提示文本。
fn prompt_recorded(frames: &[RecordedFrame], prompt: &str) -> bool {
    frames.iter().any(|frame| {
        frame.dir == "out"
            && frame.frame["method"] == "session/prompt"
            && frame.frame["params"]["prompt"]
                .as_array()
                .is_some_and(|blocks| blocks.iter().any(|block| block["text"] == prompt))
    })
}

fn file_matches_tag(path: &Path, tag: &str) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some(rest) = name
        .strip_prefix(tag)
        .and_then(|rest| rest.strip_prefix('-'))
    else {
        return false;
    };
    let Some(body) = rest.strip_suffix(".jsonl") else {
        return false;
    };
    body.split('-')
        .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
}

#[derive(Debug)]
struct RecordedFrame {
    seq: u64,
    dir: String,
    frame: Value,
}

fn has_method(frames: &[RecordedFrame], dir: &str, method: &str) -> bool {
    frames
        .iter()
        .any(|frame| frame.dir == dir && frame.frame["method"] == method)
}

fn has_type(frames: &[RecordedFrame], dir: &str, kind: &str) -> bool {
    frames
        .iter()
        .any(|frame| frame.dir == dir && frame.frame["type"] == kind)
}

/// 每个文件的信封统一：方向只有 out/in，seq 从 1 起严格递增。
fn assert_envelope(tag: &str, frames: &[RecordedFrame]) {
    let mut previous = 0;
    for frame in frames {
        assert!(
            frame.dir == "out" || frame.dir == "in",
            "{tag} 的 dir 只能是 out/in：{}",
            frame.dir
        );
        assert!(
            frame.seq > previous,
            "{tag} 的 seq 应严格递增：上一条 {previous}，当前 {}",
            frame.seq
        );
        previous = frame.seq;
    }
}

async fn run_acp(root: &Path) {
    let db = Db::open(root.join("moon.db")).await.unwrap();
    let state = AppState::new_with_options(
        db,
        root.join("sessions"),
        AppStateOptions::default(),
    )
    .await
    .unwrap();
    let harness = state
        .custom_harness_store
        .create(CreateCustomHarnessInput {
            name: "fake-acp".to_string(),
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

    let workspace = root.join("acp-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut stream = adapter.run(RunInput {
        prompt: ACP_RECORD_PROMPT.to_string(),
        workspace_dir: workspace.to_string_lossy().into_owned(),
        additional_directories: Vec::new(),
        config: None,
        session: None,
        permission_mode: None,
        timeout: None,
        system_prompt: None,
        system_prompt_delivered: false,
        moon: None,
    });
    let mut events = 0;
    while let Some(item) = stream.next().await {
        item.expect("ACP 运行不应失败");
        events += 1;
    }
    assert!(events > 0, "ACP 运行应产生事件");
}

async fn run_zcode_app_server(root: &Path) {
    let workspace = root.join("zcode-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let script = workspace.join("fake-app-server.js");
    std::fs::write(
        &script,
        r#"
let buffer = '';
let pendingCreate = null;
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
      pendingCreate = message;
      process.stdout.write(JSON.stringify({
        id: 'server-1',
        method: 'session/requestRuntimePreferences',
        params: { sessionId: 'sess-frame-1', scope: 'runtime-materialization' },
      }) + '\n');
    } else if (pendingCreate && message.id === 'server-1') {
      process.stdout.write(JSON.stringify({
        id: pendingCreate.id,
        result: { session: { sessionId: 'sess-frame-1' } },
      }) + '\n');
      pendingCreate = null;
    } else if (message.method === 'session/subscribe') {
      process.stdout.write(JSON.stringify({
        id: message.id,
        result: { eventSeq: 0, events: [], sessionId: 'sess-frame-1' },
      }) + '\n');
    } else if (message.method === 'session/send') {
      process.stdout.write(JSON.stringify({
        id: message.id,
        result: { accepted: true, sessionId: 'sess-frame-1' },
      }) + '\n');
      process.stdout.write(JSON.stringify({
        method: 'session/event',
        params: {
          sessionId: 'sess-frame-1',
          type: 'model.streaming',
          payload: { kind: 'text_delta', delta: '你好' },
        },
      }) + '\n');
      process.stdout.write(JSON.stringify({
        method: 'session/event',
        params: {
          sessionId: 'sess-frame-1',
          type: 'turn.completed',
          payload: { response: '你好，世界', tokenCount: 12, toolCallCount: 0, duration: 5 },
        },
      }) + '\n');
    } else if (message.method) {
      process.stdout.write(JSON.stringify({ id: message.id, result: {} }) + '\n');
    }
  }
});
"#,
    )
    .unwrap();

    let mut stream = ZcodeAdapter::new(None).run(RunInput {
        prompt: "请回复".to_string(),
        workspace_dir: workspace.to_string_lossy().into_owned(),
        additional_directories: Vec::new(),
        config: model_config(json!({ "zcodeBin": script.to_string_lossy() })),
        session: None,
        permission_mode: Some(RoomPermissionMode::Plan),
        timeout: None,
        system_prompt: None,
        system_prompt_delivered: false,
        moon: None,
    });
    let mut events = 0;
    while let Some(item) = stream.next().await {
        item.expect("zcode app-server 运行不应失败");
        events += 1;
    }
    assert!(events > 0, "zcode app-server 运行应产生事件");
}

async fn run_codex(root: &Path) {
    let workspace = root.join("codex-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let user_home = root.join("codex-user-home");
    std::fs::create_dir_all(&user_home).unwrap();
    std::fs::write(user_home.join("config.toml"), "model = \"fixture\"\n").unwrap();
    std::fs::write(user_home.join("auth.json"), "{\"token\":\"fixture\"}").unwrap();
    let _env = EnvGuard::set("MOON_CODEX_USER_HOME", &user_home);

    let script = workspace.join("fake-codex.js");
    std::fs::write(
        &script,
        r#"
let stdin = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (chunk) => { stdin += chunk; });
process.stdin.on('end', () => {
  console.log(JSON.stringify({ type: 'thread.started', thread_id: 'thread-frame' }));
  console.log(JSON.stringify({ type: 'item.completed', item: { id: 'i1', type: 'agent_message', text: '收到' } }));
  console.log(JSON.stringify({ type: 'turn.completed', usage: { input_tokens: 10, output_tokens: 5 } }));
});
"#,
    )
    .unwrap();

    let storage = root.join("codex-session");
    let mut stream = CodexAdapter::new(None).run(RunInput {
        prompt: "请处理这个任务".to_string(),
        workspace_dir: workspace.to_string_lossy().into_owned(),
        additional_directories: Vec::new(),
        config: model_config(json!({ "codexBin": script.to_string_lossy() })),
        session: Some(RunSessionContext {
            harness_session_id: Some("thread-old".to_string()),
            storage_dir: storage.to_string_lossy().into_owned(),
            last_context_message_id: 0,
            system_prompt_hash: None,
        }),
        permission_mode: Some(RoomPermissionMode::Auto),
        timeout: None,
        system_prompt: None,
        system_prompt_delivered: false,
        moon: None,
    });
    let mut events = 0;
    while let Some(item) = stream.next().await {
        item.expect("codex 运行不应失败");
        events += 1;
    }
    assert!(events > 0, "codex 运行应产生事件");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn records_all_three_transports() {
    require_node();
    let _guard = crate::common::env_lock();
    let root = tempfile::tempdir().unwrap();
    let record_dir = root.path().join("frames");
    let _record = EnvGuard::set("MOON_FRAME_RECORD_DIR", &record_dir);
    let _transport = EnvGuard::set("MOON_ZCODE_TRANSPORT", "app-server");

    run_acp(root.path()).await;
    run_zcode_app_server(root.path()).await;
    run_codex(root.path()).await;

    // 并发用例可能把其他 `acp-*` 录制文件写进同一目录；只校验本用例提示所在的文件。
    let mut acp_files: Vec<Vec<RecordedFrame>> = read_tag_files(&record_dir, "acp")
        .into_iter()
        .filter(|frames| prompt_recorded(frames, ACP_RECORD_PROMPT))
        .collect();
    assert_eq!(
        acp_files.len(),
        1,
        "应恰好有一个包含本次提示的 ACP 录制文件：{acp_files:?}"
    );
    let acp = acp_files.remove(0);
    assert_envelope("acp", &acp);
    assert!(has_method(&acp, "out", "initialize"), "缺少 ACP initialize：{acp:?}");
    assert!(has_method(&acp, "out", "session/new"), "缺少 ACP session/new：{acp:?}");
    assert!(
        has_method(&acp, "out", "session/prompt"),
        "缺少 ACP session/prompt：{acp:?}"
    );
    assert!(
        has_method(&acp, "in", "session/update"),
        "ACP 通知应记为 in：{acp:?}"
    );

    let zcode = read_tag(&record_dir, "zcode-app-server");
    assert_envelope("zcode-app-server", &zcode);
    assert!(
        has_method(&zcode, "out", "session/create"),
        "缺少 zcode session/create：{zcode:?}"
    );
    assert!(
        has_method(&zcode, "out", "session/send"),
        "缺少 zcode session/send：{zcode:?}"
    );
    assert!(
        has_method(&zcode, "in", "session/requestRuntimePreferences"),
        "zcode 反向请求应记为 in：{zcode:?}"
    );
    assert!(
        has_method(&zcode, "in", "session/event"),
        "zcode 通知应记为 in：{zcode:?}"
    );

    let codex = read_tag(&record_dir, "codex");
    assert_envelope("codex", &codex);
    assert!(
        has_type(&codex, "in", "thread.started"),
        "缺少 codex thread.started：{codex:?}"
    );
    assert!(
        has_type(&codex, "in", "turn.completed"),
        "缺少 codex turn.completed：{codex:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recording_is_off_by_default() {
    require_node();
    let _guard = crate::common::env_lock();
    let _off = EnvGuard::unset("MOON_FRAME_RECORD_DIR");
    let root = tempfile::tempdir().unwrap();
    let record_dir = root.path().join("frames");
    std::fs::create_dir_all(&record_dir).unwrap();

    run_acp(root.path()).await;

    let entries: Vec<_> = std::fs::read_dir(&record_dir)
        .unwrap()
        .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
        .collect();
    assert!(
        entries.is_empty(),
        "未设置 MOON_FRAME_RECORD_DIR 时不应产生录制文件：{entries:?}"
    );
}

// ---------------------------------------------------------------------------
// 录制降级与原始行回归。
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recording_failure_does_not_break_runs() {
    require_node();
    let _guard = crate::common::env_lock();
    let root = tempfile::tempdir().unwrap();
    let blocker = root.path().join("blocked");
    std::fs::write(&blocker, "not a directory").unwrap();
    let _record = EnvGuard::set("MOON_FRAME_RECORD_DIR", blocker.join("frames"));

    // 录制目录无法创建时只降级为无录制，ACP 运行必须照常完成。
    run_acp(root.path()).await;
}

#[tokio::test]
async fn unterminated_lines_are_recorded_as_raw() {
    let _guard = crate::common::env_lock();
    let root = tempfile::tempdir().unwrap();
    let record_dir = root.path().join("frames");
    let _record = EnvGuard::set("MOON_FRAME_RECORD_DIR", &record_dir);

    let writer_recorder = FrameRecorder::from_env("raw-writer").expect("应开启录制");
    let mut writer = RecordingWriter::new(Vec::new(), Some(writer_recorder.clone()));
    tokio::io::AsyncWriteExt::write_all(&mut writer, b"partial-write")
        .await
        .unwrap();
    tokio::io::AsyncWriteExt::shutdown(&mut writer).await.unwrap();
    let writer_text = std::fs::read_to_string(writer_recorder.path()).unwrap();
    assert!(
        writer_text.contains("\"raw\":\"partial-write\""),
        "写入端的 EOF 残留应记为 raw：{writer_text}"
    );

    let reader_recorder = FrameRecorder::from_env("raw-reader").expect("应开启录制");
    let source: &[u8] = b"partial-read";
    let mut reader = RecordingReader::new(source, Some(reader_recorder.clone()));
    let mut sink = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut sink)
        .await
        .unwrap();
    let reader_text = std::fs::read_to_string(reader_recorder.path()).unwrap();
    assert!(
        reader_text.contains("\"raw\":\"partial-read\""),
        "读取端的 EOF 残留应记为 raw：{reader_text}"
    );
}

#[test]
fn shared_recorder_reopens_when_record_dir_changes() {
    let _guard = crate::common::env_lock();
    let root = tempfile::tempdir().unwrap();
    let first_dir = root.path().join("first");
    let second_dir = root.path().join("second");
    let _record = EnvGuard::set("MOON_FRAME_RECORD_DIR", &first_dir);

    let first = FrameRecorder::shared("shared-dir-test").expect("应开启录制");
    first.record("out", &json!({ "method": "first" }));
    std::env::set_var("MOON_FRAME_RECORD_DIR", &second_dir);
    let second = FrameRecorder::shared("shared-dir-test").expect("换目录后应重建");
    second.record("out", &json!({ "method": "second" }));

    let first_path = first.path().to_path_buf();
    let second_path = second.path().to_path_buf();
    assert_ne!(first_path, second_path, "换目录后应打开新文件");
    let first_text = std::fs::read_to_string(&first_path).unwrap();
    let second_text = std::fs::read_to_string(&second_path).unwrap();
    assert!(
        first_text.contains("\"first\""),
        "第一个目录应收到第一帧：{first_text}"
    );
    assert!(
        !first_text.contains("\"second\""),
        "换目录后不应再写旧文件：{first_text}"
    );
    assert!(
        second_text.contains("\"second\""),
        "第二个目录应收到第二帧：{second_text}"
    );
}

// ---------------------------------------------------------------------------
// 协议夹具生成（任务 2 的回放测试使用）。
//
// 夹具由假 agent / 临时脚本走真实适配器录制，再清洗临时目录路径，避免把
// 本机用户名与临时路径带进仓库。改动假 agent 或协议后手工重跑：
//
//   cargo test -j 2 --manifest-path server-rs/Cargo.toml --test frame_recording \
//     -- --ignored write_protocol_fixtures
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn write_protocol_fixtures() {
    require_node();
    let _guard = crate::common::env_lock();
    let root = tempfile::tempdir().unwrap();
    let record_dir = root.path().join("frames");
    let _record = EnvGuard::set("MOON_FRAME_RECORD_DIR", &record_dir);
    let _transport = EnvGuard::set("MOON_ZCODE_TRANSPORT", "app-server");

    run_acp(root.path()).await;
    run_zcode_app_server(root.path()).await;
    run_codex(root.path()).await;

    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/frames");
    std::fs::create_dir_all(&fixtures).unwrap();
    for (tag, name) in [
        ("acp", "acp-basic.jsonl"),
        ("zcode-app-server", "zcode-basic.jsonl"),
        ("codex", "codex-basic.jsonl"),
    ] {
        let frames = read_tag(&record_dir, tag);
        write_fixture(&frames, &fixtures.join(name), root.path());
        println!("写入 {name}：{} 帧", frames.len());
    }
}

/// 写一份夹具：替换临时根路径、校验 seq/方向，并扫描敏感键。
fn write_fixture(frames: &[RecordedFrame], path: &Path, root: &Path) {
    let root_text = root.to_string_lossy().into_owned();
    let mut lines = Vec::new();
    for frame in frames {
        let mut value = frame.frame.clone();
        scrub_strings(&mut value, &root_text);
        lines.push(
            serde_json::to_string(&json!({
                "seq": frame.seq,
                "dir": frame.dir,
                "frame": value,
            }))
            .unwrap(),
        );
    }
    let text = format!("{}\n", lines.join("\n"));
    // 序列化后反斜杠会翻倍，按同样转义形式检查临时目录是否残留。
    let escaped_root = serde_json::to_string(&root_text).unwrap();
    let escaped_root = &escaped_root[1..escaped_root.len() - 1];
    assert!(
        !text.contains(escaped_root),
        "夹具 {} 仍含临时目录路径 {root_text}",
        path.display()
    );
    assert!(
        !text.contains("\\\\\\\\?\\\\"),
        "夹具 {} 不应含 Windows 扩展路径前缀",
        path.display()
    );
    let mut keys = Vec::new();
    for line in text.lines() {
        let value: Value = serde_json::from_str(line).unwrap();
        collect_keys(&value, &mut keys);
    }
    for key in &keys {
        let lower = key.to_ascii_lowercase();
        assert!(
            !matches!(lower.as_str(), "api_key" | "apikey" | "authorization" | "token" | "secret"),
            "夹具 {} 含敏感键 {key}",
            path.display()
        );
    }
    std::fs::write(path, text).unwrap();
}

fn scrub_strings(value: &mut Value, needle: &str) {
    match value {
        Value::String(text) => {
            if text.contains(needle) {
                *text = text.replace(needle, "<fixture-root>");
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| scrub_strings(item, needle)),
        Value::Object(map) => map.values_mut().for_each(|item| scrub_strings(item, needle)),
        _ => {}
    }
}

fn collect_keys(value: &Value, keys: &mut Vec<String>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| collect_keys(item, keys)),
        Value::Object(map) => {
            for (key, item) in map {
                keys.push(key.clone());
                collect_keys(item, keys);
            }
        }
        _ => {}
    }
}
