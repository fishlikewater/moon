//! 真实 harness 夹具采集：需要本机已安装并登录 zcode / codex，默认不参与常规测试。
//!
//! 运行：
//! `cargo test -j 2 --manifest-path server-rs/Cargo.toml --test real_frame_capture -- --ignored --nocapture`
//!
//! 采集后用临时目录之外的真实适配器走一遍，清洗临时路径与敏感键，写入
//! `tests/fixtures/frames/real-<harness>-basic.jsonl`。若因凭据或额度失败，
//! 测试会直接失败，不生成夹具。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::StreamExt;
use moon_server::adapters::zcode::ZcodeAdapter;
use moon_server::adapters::{CodexAdapter, HarnessAdapter};
use moon_server::domain::agent::ModelConfig;
use moon_server::domain::interaction::{
    InteractionBroker, InteractionDecision, InteractionFuture, InteractionRequest,
};
use moon_server::domain::room::RoomPermissionMode;
use moon_server::domain::run_event::{RunEvent, RunInput};
use serde_json::{json, Value};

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

fn model_config(value: Value) -> Option<ModelConfig> {
    value.as_object().cloned()
}

struct Captured {
    frames: Vec<(u64, String, Value)>,
}

fn read_tag(dir: &Path, tag: &str) -> Captured {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("录制目录应存在")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                return false;
            };
            let Some(rest) = name.strip_prefix(tag).and_then(|rest| rest.strip_prefix('-')) else {
                return false;
            };
            rest.strip_suffix(".jsonl")
                .map(|body| {
                    body.split('-')
                        .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
                })
                .unwrap_or(false)
        })
        .collect();
    files.sort();
    assert!(!files.is_empty(), "没有找到 tag={tag} 的录制文件");
    let mut frames = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let value: Value = serde_json::from_str(line).unwrap();
            frames.push((
                value["seq"].as_u64().expect("每行应有 seq"),
                value["dir"].as_str().expect("每行应有 dir").to_string(),
                value["frame"].clone(),
            ));
        }
    }
    Captured { frames }
}

fn write_fixture(captured: &Captured, name: &str, replacements: &[PathBuf]) {
    let needles = fixture_needles(replacements);
    let mut lines = Vec::new();
    for (seq, dir, frame) in &captured.frames {
        let mut value = frame.clone();
        for needle in &needles {
            scrub(&mut value, needle);
        }
        scrub_absolute_paths(&mut value);
        scrub_provider_urls(&mut value);
        scrub_identifiers(&mut value);
        lines.push(
            serde_json::to_string(&json!({ "seq": seq, "dir": dir, "frame": value })).unwrap(),
        );
    }
    let text = format!("{}\n", lines.join("\n"));
    for needle in &needles {
        for variant in path_variants(needle) {
            let escaped = serde_json::to_string(&variant).unwrap();
            let escaped = &escaped[1..escaped.len() - 1];
            assert!(
                !text.contains(escaped),
                "夹具 {name} 仍含路径 {variant}"
            );
        }
    }
    let mut keys = Vec::new();
    for line in text.lines() {
        let value: Value = serde_json::from_str(line).unwrap();
        collect_keys(&value, &mut keys);
    }
    for key in &keys {
        assert!(
            !is_sensitive_key(key),
            "夹具 {name} 含敏感键 {key}"
        );
    }
    assert!(
        !text.contains("instanceToken"),
        "夹具 {name} 仍含实例标识"
    );
    let path = Path::new(FIXTURE_DIR).join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    println!("写入 {}：{} 帧", path.display(), captured.frames.len());
}

/// 需要清洗的路径：显式传入的临时根目录与用户 home 目录。
fn fixture_needles(replacements: &[PathBuf]) -> Vec<String> {
    let mut needles: Vec<String> = replacements
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        needles.push(PathBuf::from(home).to_string_lossy().into_owned());
    }
    needles
}

/// 路径在 JSON 字符串里可能是原文、双反斜杠转义或正斜杠三种形态。
fn path_variants(needle: &str) -> [String; 3] {
    [
        needle.to_string(),
        needle.replace('\\', "\\\\"),
        needle.replace('\\', "/"),
    ]
}

fn scrub(value: &mut Value, needle: &str) {
    match value {
        Value::String(text) => {
            for variant in path_variants(needle) {
                if !variant.is_empty() && text.contains(&variant) {
                    *text = text.replace(&variant, "<fixture-root>");
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| scrub(item, needle)),
        Value::Object(map) => map.values_mut().for_each(|item| scrub(item, needle)),
        _ => {}
    }
}

/// 兜底：仍带本机盘符或用户目录片段的字符串整体替换，避免泄露安装路径。
fn scrub_absolute_paths(value: &mut Value) {
    match value {
        Value::String(text) => {
            let backslash = '\\';
            let drive = format!("C:{backslash}");
            let users = format!("Users{backslash}");
            if text.contains(&drive) || text.contains("C:/") || text.contains(&users) {
                *text = "<fixture-path>".to_string();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(scrub_absolute_paths),
        Value::Object(map) => map.values_mut().for_each(scrub_absolute_paths),
        _ => {}
    }
}

/// 兜底：非本机地址整体替换，避免把用户私有供应商端点带进夹具。
fn scrub_provider_urls(value: &mut Value) {
    match value {
        Value::String(text) => {
            let external = (text.contains("http://") || text.contains("https://"))
                && !text.contains("127.0.0.1")
                && !text.contains("localhost");
            if external {
                *text = "<fixture-provider-url>".to_string();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(scrub_provider_urls),
        Value::Object(map) => map.values_mut().for_each(scrub_provider_urls),
        _ => {}
    }
}

/// 会话数据库标识由本机路径派生，不进入夹具；供应商端点与凭据类字段同样不进入。
fn scrub_identifiers(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !is_sensitive_key(key));
            for (key, item) in map.iter_mut() {
                match key.as_str() {
                    "databaseId" => {
                        *item = Value::String("<fixture-database-id>".to_string());
                        continue;
                    }
                    "providerHostname" => {
                        *item = Value::String("<fixture-provider-host>".to_string());
                        continue;
                    }
                    "baseURL" => {
                        *item = Value::String("<fixture-provider-url>".to_string());
                        continue;
                    }
                    "providerId" => {
                        *item = Value::String("<fixture-provider-id>".to_string());
                        continue;
                    }
                    _ => {}
                }
                scrub_identifiers(item);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(scrub_identifiers),
        _ => {}
    }
}

/// 令牌、密钥、授权与密码类键：`instanceToken` 命中，`input_tokens`/`tokenCount` 不命中。
fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    (lower.ends_with("token") && !lower.ends_with("tokens"))
        || lower.ends_with("apikey")
        || lower.contains("api_key")
        || lower.contains("authorization")
        || lower.contains("secret")
        || lower.contains("password")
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

fn zcode_model_config() -> Option<ModelConfig> {
    let Ok(provider) = std::env::var("MOON_SMOKE_PROVIDER_ID") else {
        return None;
    };
    let Ok(model) = std::env::var("MOON_SMOKE_MODEL") else {
        return None;
    };
    let mut config = ModelConfig::new();
    config.insert("providerId".to_string(), Value::String(provider));
    config.insert("model".to_string(), Value::String(model));
    if let Ok(level) = std::env::var("MOON_SMOKE_REASONING_LEVEL") {
        config.insert("reasoningLevel".to_string(), Value::String(level));
    }
    Some(config)
}

async fn run_and_require_reply(adapter: ArcAdapter, input: RunInput) -> Vec<RunEvent> {
    let mut events = Vec::new();
    let mut stream = adapter.run(input);
    while let Some(item) = stream.next().await {
        events.push(item.expect("真实运行不应返回适配器错误"));
    }
    assert!(
        events
            .iter()
            .any(|event| matches!(event, RunEvent::Final(text) if !text.trim().is_empty())),
        "真实运行必须产生非空最终回复：{events:?}"
    );
    events
}

/// 采集权限帧用的自动应答 broker：一律选择名为 `allow_once` 的选项。
struct AllowOnceBroker;

impl InteractionBroker for AllowOnceBroker {
    fn request(&self, request: InteractionRequest) -> InteractionFuture<'_> {
        Box::pin(async move {
            let option_id = request
                .options
                .iter()
                .find(|option| option.kind == "allow_once")
                .map(|option| option.id.clone())
                .unwrap_or_default();
            Ok(if option_id.is_empty() {
                InteractionDecision::Declined
            } else {
                InteractionDecision::selected(option_id)
            })
        })
    }
}

async fn run_with_broker_and_collect(
    adapter: ArcAdapter,
    input: RunInput,
    broker: Arc<dyn InteractionBroker>,
) -> Vec<RunEvent> {
    let mut events = Vec::new();
    let mut stream = adapter.run_with_interactions(input, Some(broker), None);
    while let Some(item) = stream.next().await {
        match item {
            Ok(event) => events.push(event),
            Err(error) => {
                eprintln!("真实运行提前结束：{}", error.message);
                break;
            }
        }
    }
    events
}

type ArcAdapter = std::sync::Arc<dyn HarnessAdapter>;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "需要本机真实 zcode 与可用模型额度"]
async fn capture_zcode_fixture() {
    let _guard = crate::common::env_lock();
    let root = tempfile::tempdir().unwrap();
    let record_dir = root.path().join("frames");
    let _record = EnvGuard::set("MOON_FRAME_RECORD_DIR", &record_dir);
    let _transport = EnvGuard::set("MOON_ZCODE_TRANSPORT", "app-server");

    let workspace = root.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    run_and_require_reply(
        std::sync::Arc::new(ZcodeAdapter::new(None)),
        RunInput {
            prompt: "只回复两个字：收到".to_string(),
            workspace_dir: workspace.to_string_lossy().into_owned(),
            additional_directories: Vec::new(),
            config: zcode_model_config(),
            session: None,
            permission_mode: Some(RoomPermissionMode::Plan),
            timeout: Some(std::time::Duration::from_secs(180)),
            system_prompt: None,
            system_prompt_delivered: false,
            moon: None,
        },
    )
    .await;

    let captured = read_tag(&record_dir, "zcode-app-server");
    write_fixture(&captured, "real-zcode-basic.jsonl", &[root.path().to_path_buf()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "需要本机真实 zcode、可用额度与写文件权限"]
async fn capture_zcode_permission_fixture() {
    let _guard = crate::common::env_lock();
    let root = tempfile::tempdir().unwrap();
    // 调试期保留录制文件，便于确认真实权限请求的方法名。
    let record_dir = std::env::temp_dir().join("moon-permission-capture");
    let _ = std::fs::remove_dir_all(&record_dir);
    let _record = EnvGuard::set("MOON_FRAME_RECORD_DIR", &record_dir);
    let _transport = EnvGuard::set("MOON_ZCODE_TRANSPORT", "app-server");

    let workspace = root.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    run_with_broker_and_collect(
        std::sync::Arc::new(ZcodeAdapter::new(None)),
        RunInput {
            prompt: "必须使用 Bash 工具执行这条命令：echo hi > moon-approval.txt 。执行完只回复两个字：完成"
                .to_string(),
            workspace_dir: workspace.to_string_lossy().into_owned(),
            additional_directories: Vec::new(),
            config: zcode_model_config(),
            session: None,
            permission_mode: Some(RoomPermissionMode::Auto),
            timeout: Some(std::time::Duration::from_secs(240)),
            system_prompt: None,
            system_prompt_delivered: false,
            moon: None,
        },
        std::sync::Arc::new(AllowOnceBroker),
    )
    .await;

    let captured = read_tag(&record_dir, "zcode-app-server");
    for (seq, dir, frame) in &captured.frames {
        let label = frame
            .get("method")
            .and_then(Value::as_str)
            .or_else(|| frame.get("type").and_then(Value::as_str))
            .unwrap_or("");
        if label == "interaction/requestPermission" {
            eprintln!("{seq}\t{dir}\t{label}\t{}", frame.get("params").cloned().unwrap_or(Value::Null));
        } else {
            eprintln!("{seq}\t{dir}\t{label}");
        }
    }
    let has_permission = captured.frames.iter().any(|(_, _, frame)| {
        frame.get("method").and_then(Value::as_str) == Some("interaction/requestPermission")
    });
    assert!(
        has_permission,
        "真实运行未产生 interaction/requestPermission，无法采集权限夹具"
    );
    // 真实协议要求回所选 option 的 response；任一 permission 应答必须是 allow。
    let permission_ids: Vec<&Value> = captured
        .frames
        .iter()
        .filter(|(_, _, frame)| {
            frame.get("method").and_then(Value::as_str) == Some("interaction/requestPermission")
        })
        .map(|(_, _, frame)| frame.get("id").unwrap_or(&Value::Null))
        .collect();
    let responses: Vec<&Value> = captured
        .frames
        .iter()
        .filter(|(_, dir, frame)| {
            dir == "out"
                && frame.get("result").is_some()
                && permission_ids.iter().any(|id| Some(*id) == frame.get("id"))
        })
        .map(|(_, _, frame)| frame.get("result").unwrap_or(&Value::Null))
        .collect();
    assert!(
        !responses.is_empty() && responses.iter().all(|result| result["decision"] == "allow"),
        "权限应答必须是所选 option 的 response：{responses:?}"
    );
    write_fixture(
        &captured,
        "real-zcode-permission.jsonl",
        &[root.path().to_path_buf()],
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "需要本机真实 codex 与可用额度"]
async fn capture_codex_fixture() {
    let _guard = crate::common::env_lock();
    let root = tempfile::tempdir().unwrap();
    let record_dir = root.path().join("frames");
    let _record = EnvGuard::set("MOON_FRAME_RECORD_DIR", &record_dir);

    let workspace = root.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    // 本机默认模型可能绑定到 ChatGPT 账号不支持的 provider；允许显式覆盖。
    let model = std::env::var("MOON_SMOKE_CODEX_MODEL")
        .unwrap_or_else(|_| "gpt-5-codex".to_string());
    run_and_require_reply(
        std::sync::Arc::new(CodexAdapter::new(None)),
        RunInput {
            prompt: "只回复两个字：收到".to_string(),
            workspace_dir: workspace.to_string_lossy().into_owned(),
            additional_directories: Vec::new(),
            config: model_config(json!({ "model": model })),
            session: None,
            permission_mode: Some(RoomPermissionMode::Plan),
            timeout: Some(std::time::Duration::from_secs(180)),
            system_prompt: None,
            system_prompt_delivered: false,
            moon: None,
        },
    )
    .await;

    let captured = read_tag(&record_dir, "codex");
    write_fixture(&captured, "real-codex-basic.jsonl", &[root.path().to_path_buf()]);
}
