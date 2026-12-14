//! 工作流脚本发现与 QuickJS 执行。
//!
//! 脚本从数据目录 `workflows/` 读取，只支持同步顺序调用：
//! `workflow(name, {version}, body)`、`title(text)`、`step(name, fn)`、
//! `agent(name, {agentId?, brief})`、`stop(reason)`。
//!
//! 脚本在 `spawn_blocking` 线程内同步执行；host 原语通过克隆的 tokio
//! `Handle::block_on` 访问存储与智能体服务。命名步骤的结果落库，重放时
//! 直接返回缓存，避免重复副作用。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rquickjs::{Array, Context, Ctx, Function, Object, Runtime, Value as JsValue};
use serde_json::Value;
use tokio::runtime::Handle;

use crate::domain::workflow::{
    WorkflowDefinition, WorkflowStep, WorkflowStepKind, WorkflowStepStatus,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::services::remote_access::hash_token;
use crate::store::workflows::WorkflowStore;

/// 单个脚本可用的最大内存。
const SCRIPT_MEMORY_LIMIT: usize = 64 * 1024 * 1024;
/// 脚本执行的 JS 墙钟上限；host 原语返回后重新计时。
const SCRIPT_TIME_LIMIT: Duration = Duration::from_secs(30);
/// 定义扫描时单脚本顶层执行的墙钟上限（防止 `while(true)` 卡住列表接口）。
const DEFINITION_TIME_LIMIT: Duration = Duration::from_secs(2);
/// `title` 截断长度。
const TITLE_MAX_CHARS: usize = 200;
/// 脚本主动结束的哨兵前缀。
const STOP_SENTINEL: &str = "__MOON_STOP__:";
/// 等待人工回答/外部信号的哨兵前缀。
const WAIT_SENTINEL: &str = "__MOON_WAIT__:";
/// 取消的哨兵前缀。
const CANCEL_SENTINEL: &str = "__MOON_CANCELLED__";

/// 脚本可见的全局包装器；真正的 host 函数以 `__moon_` 前缀注入。
const PRELUDE: &str = r#"
globalThis.__moon_defs = [];
globalThis.__moon_assert_active = () => {
  if (JSON.parse(__moon_cancel_check()).cancelled) throw new Error("__MOON_CANCELLED__");
};
globalThis.workflow = (name, options, body) => {
  const version = options && typeof options.version === "number" ? options.version : NaN;
  if (!Number.isInteger(version)) throw new Error("workflow options.version 必须是整数");
  if (typeof body !== "function") throw new Error("workflow body 必须是函数");
  __moon_register(String(name), version);
  globalThis.__moon_defs.push({ name: String(name), version: version, body: body });
};
globalThis.title = (text) => {
  __moon_assert_active();
  const reply = JSON.parse(__moon_title(String(text)));
  if (!reply.ok) throw new Error(reply.error);
};
globalThis.step = (name, fn) => {
  __moon_assert_active();
  const cached = JSON.parse(__moon_step_cached(String(name)));
  if (cached.hit) return cached.value;
  const value = fn();
  const reply = JSON.parse(__moon_step_save(String(name), JSON.stringify(value === undefined ? null : value)));
  if (!reply.ok) throw new Error(reply.error);
  return value;
};
globalThis.agent = (name, options) => {
  __moon_assert_active();
  const cached = JSON.parse(__moon_agent_cached(String(name)));
  if (cached.hit) return cached.value;
  const reply = JSON.parse(__moon_agent(String(name), JSON.stringify(options || {})));
  if (!reply.ok) throw new Error(reply.error);
  return reply.value;
};
globalThis.ask = (name, options) => {
  __moon_assert_active();
  const cached = JSON.parse(__moon_step_cached(String(name)));
  if (cached.hit) return cached.value;
  const reply = JSON.parse(__moon_ask(String(name), JSON.stringify(options || {})));
  if (!reply.ok) throw new Error(reply.error);
  return reply.value;
};
globalThis.wait = (name) => {
  __moon_assert_active();
  const cached = JSON.parse(__moon_step_cached(String(name)));
  if (cached.hit) return cached.value;
  const reply = JSON.parse(__moon_wait(String(name)));
  if (!reply.ok) throw new Error(reply.error);
  return reply.value;
};
globalThis.stop = (reason) => { throw new Error("__MOON_STOP__:" + String(reason)); };
"#;

#[derive(Debug, Clone)]
pub struct LoadedScript {
    pub name: String,
    pub version: i64,
    pub file: String,
    pub script_hash: String,
    pub source: String,
}

/// 一次脚本执行的输入。
pub struct Execution {
    pub run_id: i64,
    pub room_id: i64,
    pub script: LoadedScript,
    pub payload: Value,
    pub store: WorkflowStore,
    pub cancel: Arc<AtomicBool>,
    /// 运行智能体；由 `WorkflowService` 注入，复用房间串行队列。
    pub agent: Arc<dyn Fn(&str, AgentCall) -> AppResult<Value> + Send + Sync>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCall {
    pub agent_id: Option<i64>,
    pub brief: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionStatus {
    Completed,
    Stopped,
    Cancelled,
    /// 等待人工回答或外部信号；消息用于运行暂停说明。
    Waiting(String),
}

#[derive(Debug, Clone)]
pub struct ExecutionOutcome {
    pub status: ExecutionStatus,
    pub result: Option<Value>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WorkflowRuntime {
    dir: PathBuf,
    script_time_limit: Duration,
    definition_time_limit: Duration,
}

impl WorkflowRuntime {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            script_time_limit: SCRIPT_TIME_LIMIT,
            definition_time_limit: DEFINITION_TIME_LIMIT,
        }
    }

    #[cfg(test)]
    fn with_limits(dir: PathBuf, script: Duration, definition: Duration) -> Self {
        Self {
            dir,
            script_time_limit: script,
            definition_time_limit: definition,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 列出所有定义；坏脚本以 `valid=false` 返回，不影响其他文件。
    ///
    /// 扫描与顶层求值都在阻塞线程内完成，单个脚本有独立的墙钟上限。
    pub async fn definitions(&self) -> Vec<WorkflowDefinition> {
        let dir = self.dir.clone();
        let limit = self.definition_time_limit;
        match tokio::task::spawn_blocking(move || definitions_blocking(&dir, limit)).await {
            Ok(definitions) => definitions,
            Err(error) => {
                tracing::error!(%error, "工作流定义扫描线程失败");
                Vec::new()
            }
        }
    }

    /// 加载指定 name（可选 version）的脚本；未指定版本时取最高版本。
    pub async fn load(&self, name: &str, version: Option<i64>) -> AppResult<LoadedScript> {
        let dir = self.dir.clone();
        let limit = self.definition_time_limit;
        let name = name.to_string();
        match tokio::task::spawn_blocking(move || load_blocking(&dir, &name, version, limit)).await {
            Ok(result) => result,
            Err(error) => Err(AppError::with_source(
                ErrorCode::InternalError,
                "工作流加载线程失败",
                error,
            )),
        }
    }

    /// 执行脚本；脚本主动停止/取消返回对应状态，其他脚本错误返回 `Err`。
    pub async fn execute(&self, execution: Execution) -> AppResult<ExecutionOutcome> {
        let handle = Handle::current();
        let limit = self.script_time_limit;
        tokio::task::spawn_blocking(move || run_blocking(execution, handle, limit))
            .await
            .map_err(|error| {
                AppError::with_source(ErrorCode::InternalError, "工作流执行线程失败", error)
            })?
    }
}

fn script_paths(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && valid_script_file(path))
        .collect();
    paths.sort();
    paths
}

fn definitions_blocking(dir: &Path, limit: Duration) -> Vec<WorkflowDefinition> {
    let mut definitions = Vec::new();
    for path in script_paths(dir) {
        let file = file_name(&path);
        if file.ends_with(".ts") {
            definitions.push(invalid_definition(
                &file,
                "暂不支持 TypeScript 脚本，请使用 .js".to_string(),
            ));
            continue;
        }
        let source = match std::fs::read_to_string(&path) {
            Ok(source) => source,
            Err(error) => {
                definitions.push(invalid_definition(
                    &file,
                    format!("无法读取脚本：{error}"),
                ));
                continue;
            }
        };
        let hash = hash_token(&source);
        match parse_definitions(&source, limit) {
            Ok(parsed) => {
                if parsed.is_empty() {
                    definitions.push(invalid_definition(
                        &file,
                        "脚本没有注册 workflow".to_string(),
                    ));
                }
                for (name, version) in parsed {
                    definitions.push(WorkflowDefinition {
                        name,
                        version,
                        file: file.clone(),
                        script_hash: hash.clone(),
                        valid: true,
                        error: None,
                    });
                }
            }
            Err(error) => definitions.push(WorkflowDefinition {
                name: file.clone(),
                version: 0,
                file,
                script_hash: hash,
                valid: false,
                error: Some(error),
            }),
        }
    }
    definitions
}

/// 按 name（可选 version）选择最高版本的脚本；只读取通过文件名白名单的文件。
fn load_blocking(
    dir: &Path,
    name: &str,
    version: Option<i64>,
    limit: Duration,
) -> AppResult<LoadedScript> {
    let mut best: Option<(i64, PathBuf)> = None;
    for path in script_paths(dir) {
        let file = file_name(&path);
        if file.ends_with(".ts") {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(parsed) = parse_definitions(&source, limit) else {
            continue;
        };
        for (parsed_name, parsed_version) in parsed {
            if parsed_name != name {
                continue;
            }
            if version.is_some_and(|want| want != parsed_version) {
                continue;
            }
            let better = best
                .as_ref()
                .map_or(true, |(current, _)| parsed_version > *current);
            if better {
                best = Some((parsed_version, path.clone()));
            }
        }
    }
    let Some((chosen_version, path)) = best else {
        let suffix = version
            .map(|version| format!(" v{version}"))
            .unwrap_or_default();
        return Err(AppError::not_found(format!(
            "工作流不存在：{name}{suffix}"
        )));
    };
    let source = std::fs::read_to_string(&path).map_err(|error| {
        AppError::with_source(ErrorCode::InternalError, "读取工作流脚本失败", error)
    })?;
    Ok(LoadedScript {
        name: name.to_string(),
        version: chosen_version,
        file: file_name(&path),
        script_hash: hash_token(&source),
        source,
    })
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// 只允许简单文件名；隐藏文件、子目录与特殊字符一律跳过。
fn valid_script_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if name.starts_with('.') || name.contains("..") {
        return false;
    }
    if !(name.ends_with(".js") || name.ends_with(".ts")) {
        return false;
    }
    name.chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

fn invalid_definition(file: &str, error: String) -> WorkflowDefinition {
    WorkflowDefinition {
        name: file.to_string(),
        version: 0,
        file: file.to_string(),
        script_hash: String::new(),
        valid: false,
        error: Some(error),
    }
}

/// 在单独 Runtime 中执行脚本顶层，只收集 `workflow(name, version)` 注册。
fn parse_definitions(source: &str, limit: Duration) -> Result<Vec<(String, i64)>, String> {
    let runtime = Runtime::new().map_err(|error| error.to_string())?;
    runtime.set_memory_limit(SCRIPT_MEMORY_LIMIT);
    let started = Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || started.elapsed() > limit)));
    let context = Context::full(&runtime).map_err(|error| error.to_string())?;
    context.with(|ctx| -> Result<Vec<(String, i64)>, String> {
        let registrations: Rc<RefCell<Vec<(String, i64)>>> = Rc::new(RefCell::new(Vec::new()));
        let sink = registrations.clone();
        let register = Function::new(ctx.clone(), move |name: String, version: i64| {
            sink.borrow_mut().push((name, version));
        })
        .map_err(|error| error.to_string())?;
        ctx.globals()
            .set("__moon_register", register)
            .map_err(|error| error.to_string())?;
        install_reject_stubs(&ctx).map_err(|error| error.to_string())?;
        ctx.eval::<(), _>(PRELUDE)
            .map_err(|error| parse_failure(&ctx, error))?;
        ctx.eval::<(), _>(source)
            .map_err(|error| parse_failure(&ctx, error))?;
        let parsed = std::mem::take(&mut *registrations.borrow_mut());
        Ok(parsed)
    })
}

fn parse_failure(ctx: &Ctx<'_>, error: rquickjs::Error) -> String {
    let message = exception_message(ctx, error);
    if message.contains("interrupted") {
        "脚本顶层执行超时".to_string()
    } else {
        message
    }
}

/// 注册模式下的原语只返回错误 JSON；不捕获 `Ctx`，避免 GC 泄漏。
fn install_reject_stubs<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    let reject = Function::new(ctx.clone(), |_name: String, _arg: JsValue<'js>| -> String {
        reply_error("只能在 workflow body 内调用该原语")
    })?;
    ctx.globals().set("__moon_step_cached", reject.clone())?;
    ctx.globals().set("__moon_step_save", reject.clone())?;
    ctx.globals().set("__moon_agent_cached", reject)?;
    let reject_agent = Function::new(ctx.clone(), |_name: String, _opts: String| -> String {
        reply_error("只能在 workflow body 内调用该原语")
    })?;
    ctx.globals().set("__moon_agent", reject_agent)?;
    let reject_ask = Function::new(ctx.clone(), |_name: String, _opts: String| -> String {
        reply_error("只能在 workflow body 内调用该原语")
    })?;
    ctx.globals().set("__moon_ask", reject_ask)?;
    let reject_wait = Function::new(ctx.clone(), |_name: String| -> String {
        reply_error("只能在 workflow body 内调用该原语")
    })?;
    ctx.globals().set("__moon_wait", reject_wait)?;
    let reject_title = Function::new(ctx.clone(), |_text: String| -> String {
        reply_error("只能在 workflow body 内调用该原语")
    })?;
    ctx.globals().set("__moon_title", reject_title)?;
    // 注册阶段没有取消概念；让包装器继续走到对应原语的拒绝分支。
    let never_cancelled = Function::new(ctx.clone(), || -> String {
        "{\"cancelled\":false}".to_string()
    })?;
    ctx.globals().set("__moon_cancel_check", never_cancelled)?;
    Ok(())
}

fn reply_ok() -> String {
    "{\"ok\":true}".to_string()
}

fn reply_error(message: impl Into<String>) -> String {
    serde_json::json!({ "ok": false, "error": message.into() }).to_string()
}

fn reply_value(value: &Value) -> String {
    serde_json::json!({ "ok": true, "value": value }).to_string()
}

fn reply_cached(step: Option<WorkflowStep>) -> String {
    match step {
        Some(step) if step.status == WorkflowStepStatus::Done => match step.result {
            Some(value) => serde_json::json!({ "hit": true, "value": value }).to_string(),
            None => serde_json::json!({ "hit": false }).to_string(),
        },
        _ => serde_json::json!({ "hit": false }).to_string(),
    }
}

enum ScriptError {
    Failed(AppError),
    Stopped(Option<String>),
    Cancelled,
    Waiting(String),
}

fn classify(message: String) -> ScriptError {
    if message.starts_with(CANCEL_SENTINEL) {
        return ScriptError::Cancelled;
    }
    if let Some(reason) = message.strip_prefix(WAIT_SENTINEL) {
        let reason = reason.trim().to_string();
        return ScriptError::Waiting(if reason.is_empty() {
            "等待输入".to_string()
        } else {
            reason
        });
    }
    if let Some(reason) = message.strip_prefix(STOP_SENTINEL) {
        let reason = reason.trim().to_string();
        return ScriptError::Stopped((!reason.is_empty()).then_some(reason));
    }
    if message.contains("interrupted") {
        return ScriptError::Failed(AppError::validation("脚本执行超时"));
    }
    ScriptError::Failed(AppError::validation(message))
}

fn js_failure(ctx: &Ctx<'_>, error: rquickjs::Error) -> ScriptError {
    classify(exception_message(ctx, error))
}

fn plain_failure(error: rquickjs::Error) -> ScriptError {
    ScriptError::Failed(AppError::with_source(
        ErrorCode::InternalError,
        "脚本初始化失败",
        error,
    ))
}

fn run_blocking(
    execution: Execution,
    handle: Handle,
    limit: Duration,
) -> AppResult<ExecutionOutcome> {
    match execute_script(execution, handle, limit) {
        Ok(outcome) => Ok(outcome),
        Err(ScriptError::Failed(error)) => Err(error),
        Err(ScriptError::Stopped(reason)) => Ok(ExecutionOutcome {
            status: ExecutionStatus::Stopped,
            result: None,
            error: reason,
        }),
        Err(ScriptError::Cancelled) => Ok(ExecutionOutcome {
            status: ExecutionStatus::Cancelled,
            result: None,
            error: None,
        }),
        Err(ScriptError::Waiting(message)) => Ok(ExecutionOutcome {
            status: ExecutionStatus::Waiting(message),
            result: None,
            error: None,
        }),
    }
}

fn execute_script(
    execution: Execution,
    handle: Handle,
    limit: Duration,
) -> Result<ExecutionOutcome, ScriptError> {
    let runtime = Runtime::new().map_err(plain_failure)?;
    runtime.set_memory_limit(SCRIPT_MEMORY_LIMIT);
    // host 原语（尤其智能体）不计入 JS 预算：每次 host 返回都重置计时。
    let clock = Arc::new(Mutex::new(Instant::now()));
    let interrupt_clock = Arc::clone(&clock);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        interrupt_clock
            .lock()
            .map(|started| started.elapsed() > limit)
            .unwrap_or(false)
    })));
    let context = Context::full(&runtime).map_err(plain_failure)?;

    context.with(|ctx| execute_in_context(&ctx, &execution, &handle, &clock))
}

fn execute_in_context(
    ctx: &Ctx<'_>,
    execution: &Execution,
    handle: &Handle,
    clock: &Arc<Mutex<Instant>>,
) -> Result<ExecutionOutcome, ScriptError> {
    let register = Function::new(ctx.clone(), |_name: String, _version: i64| {})
        .map_err(plain_failure)?;
    ctx.globals()
        .set("__moon_register", register)
        .map_err(|error| js_failure(ctx, error))?;
    install_runtime_stubs(ctx, execution, handle, clock)?;
    ctx.eval::<(), _>(PRELUDE)
        .map_err(|error| js_failure(ctx, error))?;
    ctx.eval::<(), _>(execution.script.source.as_str())
        .map_err(|error| js_failure(ctx, error))?;

    let defs: Array = ctx
        .globals()
        .get("__moon_defs")
        .map_err(|error| js_failure(ctx, error))?;
    let mut body: Option<Function> = None;
    for index in 0..defs.len() {
        let entry: Object = defs
            .get(index)
            .map_err(|error| js_failure(ctx, error))?;
        let name: String = entry.get("name").map_err(|error| js_failure(ctx, error))?;
        let version: i64 = entry
            .get("version")
            .map_err(|error| js_failure(ctx, error))?;
        if name == execution.script.name && version == execution.script.version {
            body = Some(entry.get("body").map_err(|error| js_failure(ctx, error))?);
            break;
        }
    }
    let Some(body) = body else {
        return Err(ScriptError::Failed(AppError::validation(format!(
            "脚本未注册工作流 {} v{}",
            execution.script.name, execution.script.version
        ))));
    };

    let payload_json = serde_json::to_string(&execution.payload).map_err(|error| {
        ScriptError::Failed(AppError::with_source(
            ErrorCode::InternalError,
            "payload 无法序列化",
            error,
        ))
    })?;
    let payload_js: JsValue = ctx
        .json_parse(payload_json)
        .map_err(|error| js_failure(ctx, error))?;
    let run_obj = Object::new(ctx.clone()).map_err(|error| js_failure(ctx, error))?;
    run_obj
        .set("id", execution.run_id)
        .map_err(|error| js_failure(ctx, error))?;
    run_obj
        .set("roomId", execution.room_id)
        .map_err(|error| js_failure(ctx, error))?;

    let value: JsValue = body
        .call((payload_js, run_obj))
        .map_err(|error| js_failure(ctx, error))?;
    let result = json_value(ctx, value).map_err(ScriptError::Failed)?;
    Ok(ExecutionOutcome {
        status: ExecutionStatus::Completed,
        result: Some(result),
        error: None,
    })
}

fn reset_clock(clock: &Arc<Mutex<Instant>>) {
    if let Ok(mut started) = clock.lock() {
        *started = Instant::now();
    }
}

fn install_runtime_stubs<'js>(
    ctx: &Ctx<'js>,
    execution: &Execution,
    handle: &Handle,
    clock: &Arc<Mutex<Instant>>,
) -> Result<(), ScriptError> {
    let run_id = execution.run_id;

    let cancel_check = execution.cancel.clone();
    let check = Function::new(ctx.clone(), move || -> String {
        if cancel_check.load(Ordering::SeqCst) {
            "{\"cancelled\":true}".to_string()
        } else {
            "{\"cancelled\":false}".to_string()
        }
    })
    .map_err(plain_failure)?;
    ctx.globals()
        .set("__moon_cancel_check", check)
        .map_err(|error| js_failure(ctx, error))?;

    let store_title = execution.store.clone();
    let handle_title = handle.clone();
    let clock_title = Arc::clone(clock);
    let title = Function::new(ctx.clone(), move |text: String| -> String {
        let text: String = text.chars().take(TITLE_MAX_CHARS).collect();
        let reply = match handle_title.block_on(store_title.set_title(run_id, &text)) {
            Ok(()) => reply_ok(),
            Err(error) => reply_error(error.message),
        };
        reset_clock(&clock_title);
        reply
    })
    .map_err(plain_failure)?;
    ctx.globals()
        .set("__moon_title", title)
        .map_err(|error| js_failure(ctx, error))?;

    let store_cached = execution.store.clone();
    let handle_cached = handle.clone();
    let clock_cached = Arc::clone(clock);
    let step_cached = Function::new(ctx.clone(), move |name: String| -> String {
        let reply = match handle_cached.block_on(store_cached.step_of(run_id, &name)) {
            Ok(step) => reply_cached(step),
            Err(error) => reply_error(error.message),
        };
        reset_clock(&clock_cached);
        reply
    })
    .map_err(plain_failure)?;
    ctx.globals()
        .set("__moon_step_cached", step_cached)
        .map_err(|error| js_failure(ctx, error))?;

    let store_step = execution.store.clone();
    let handle_step = handle.clone();
    let cancel_step = execution.cancel.clone();
    let clock_step = Arc::clone(clock);
    let step_save = Function::new(ctx.clone(), move |name: String, json: String| -> String {
        if cancel_step.load(Ordering::SeqCst) {
            return reply_error(CANCEL_SENTINEL);
        }
        let value: Value = match serde_json::from_str(&json) {
            Ok(value) => value,
            Err(error) => {
                let reply = reply_error(format!("step 结果不是合法 JSON：{error}"));
                reset_clock(&clock_step);
                return reply;
            }
        };
        let result = handle_step.block_on(async {
            store_step
                .start_step(run_id, &name, WorkflowStepKind::Step, None)
                .await?;
            store_step.finish_step(run_id, &name, &value).await
        });
        let reply = match result {
            Ok(()) => reply_ok(),
            Err(error) => {
                let _ = handle_step.block_on(store_step.fail_step(run_id, &name, &error.message));
                reply_error(error.message)
            }
        };
        reset_clock(&clock_step);
        reply
    })
    .map_err(plain_failure)?;
    ctx.globals()
        .set("__moon_step_save", step_save)
        .map_err(|error| js_failure(ctx, error))?;

    let store_agent_cached = execution.store.clone();
    let handle_agent_cached = handle.clone();
    let clock_agent_cached = Arc::clone(clock);
    let agent_cached = Function::new(ctx.clone(), move |name: String| -> String {
        let reply = match handle_agent_cached.block_on(store_agent_cached.step_of(run_id, &name)) {
            Ok(step) => reply_cached(step),
            Err(error) => reply_error(error.message),
        };
        reset_clock(&clock_agent_cached);
        reply
    })
    .map_err(plain_failure)?;
    ctx.globals()
        .set("__moon_agent_cached", agent_cached)
        .map_err(|error| js_failure(ctx, error))?;

    let store_agent = execution.store.clone();
    let handle_agent = handle.clone();
    let cancel_agent = execution.cancel.clone();
    let agent_fn = execution.agent.clone();
    let clock_agent = Arc::clone(clock);
    let agent = Function::new(
        ctx.clone(),
        move |name: String, opts_json: String| -> String {
            if cancel_agent.load(Ordering::SeqCst) {
                return reply_error(CANCEL_SENTINEL);
            }
            let call: AgentCall = match serde_json::from_str(&opts_json) {
                Ok(call) => call,
                Err(error) => return reply_error(format!("agent 选项无效：{error}")),
            };
            if let Err(error) = handle_agent.block_on(store_agent.start_step(
                run_id,
                &name,
                WorkflowStepKind::Agent,
                Some(&serde_json::json!({ "brief": call.brief })),
            )) {
                return reply_error(error.message);
            }
            let reply = match agent_fn(&name, call) {
                Ok(value) => match handle_agent
                    .block_on(store_agent.finish_step(run_id, &name, &value))
                {
                    Ok(()) => reply_value(&value),
                    Err(error) => reply_error(error.message),
                },
                Err(error) => {
                    let _ = handle_agent
                        .block_on(store_agent.fail_step(run_id, &name, &error.message));
                    reply_error(error.message)
                }
            };
            reset_clock(&clock_agent);
            reply
        },
    )
    .map_err(plain_failure)?;
    ctx.globals()
        .set("__moon_agent", agent)
        .map_err(|error| js_failure(ctx, error))?;

    let store_ask = execution.store.clone();
    let handle_ask = handle.clone();
    let cancel_ask = execution.cancel.clone();
    let clock_ask = Arc::clone(clock);
    let ask = Function::new(
        ctx.clone(),
        move |name: String, opts_json: String| -> String {
            if cancel_ask.load(Ordering::SeqCst) {
                return reply_error(CANCEL_SENTINEL);
            }
            let options: Value = match serde_json::from_str(&opts_json) {
                Ok(value) => value,
                Err(error) => return reply_error(format!("ask 选项无效：{error}")),
            };
            let question = options
                .get("question")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if question.is_empty() {
                reset_clock(&clock_ask);
                return reply_error("ask 缺少 question");
            }
            let input = serde_json::json!({
                "question": question,
                "options": options.get("options").cloned().unwrap_or(Value::Null),
            });
            let result = handle_ask.block_on(store_ask.start_waiting_step(
                run_id,
                &name,
                WorkflowStepKind::Ask,
                Some(&input),
            ));
            let reply = match result {
                Ok(()) => reply_error(format!("{WAIT_SENTINEL}{question}")),
                Err(error) => reply_error(error.message),
            };
            reset_clock(&clock_ask);
            reply
        },
    )
    .map_err(plain_failure)?;
    ctx.globals()
        .set("__moon_ask", ask)
        .map_err(|error| js_failure(ctx, error))?;

    let store_wait = execution.store.clone();
    let handle_wait = handle.clone();
    let cancel_wait = execution.cancel.clone();
    let clock_wait = Arc::clone(clock);
    let wait = Function::new(ctx.clone(), move |name: String| -> String {
        if cancel_wait.load(Ordering::SeqCst) {
            return reply_error(CANCEL_SENTINEL);
        }
        let result = handle_wait.block_on(store_wait.start_waiting_step(
            run_id,
            &name,
            WorkflowStepKind::Wait,
            None,
        ));
        let reply = match result {
            Ok(()) => reply_error(format!("{WAIT_SENTINEL}等待信号：{name}")),
            Err(error) => reply_error(error.message),
        };
        reset_clock(&clock_wait);
        reply
    })
    .map_err(plain_failure)?;
    ctx.globals()
        .set("__moon_wait", wait)
        .map_err(|error| js_failure(ctx, error))?;

    Ok(())
}

fn json_value<'js>(ctx: &Ctx<'js>, value: JsValue<'js>) -> AppResult<Value> {
    let json = ctx
        .json_stringify(value)
        .map_err(|error| AppError::validation(exception_message(ctx, error)))?;
    match json {
        Some(json) => {
            let text = json
                .to_string()
                .map_err(|error| AppError::validation(error.to_string()))?;
            Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
        }
        None => Ok(Value::Null),
    }
}

fn value_message<'js>(ctx: &Ctx<'js>, value: JsValue<'js>) -> String {
    if let Some(exception) = value.as_exception() {
        if let Some(message) = exception.message() {
            return message;
        }
    }
    ctx.json_stringify(value)
        .ok()
        .flatten()
        .and_then(|value| value.to_string().ok())
        .unwrap_or_else(|| "脚本执行失败".to_string())
}

fn exception_message<'js>(ctx: &Ctx<'js>, error: rquickjs::Error) -> String {
    if matches!(error, rquickjs::Error::Exception) {
        value_message(ctx, ctx.catch())
    } else {
        error.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    use crate::db::Db;
    use crate::domain::workflow::NewWorkflowRun;

    fn write_workflow(dir: &Path, file: &str, name: &str, version: i64) {
        fs::write(
            dir.join(file),
            format!("workflow({name:?}, {{ version: {version} }}, function () {{ return {version}; }});"),
        )
        .unwrap();
    }

    #[test]
    fn definitions_reports_js_and_rejects_ts_and_bad_script() {
        let dir = tempfile::tempdir().unwrap();
        write_workflow(dir.path(), "alpha.js", "alpha", 1);
        write_workflow(dir.path(), "beta.ts", "beta", 1);
        fs::write(dir.path().join("broken.js"), "workflow(").unwrap();
        fs::write(dir.path().join(".hidden.js"), "workflow('hidden', {version:1}, () => 1);")
            .unwrap();
        fs::write(dir.path().join("bad..name.js"), "workflow('dots', {version:1}, () => 1);")
            .unwrap();
        fs::write(dir.path().join("bad name.js"), "workflow('space', {version:1}, () => 1);")
            .unwrap();

        let definitions = definitions_blocking(dir.path(), DEFINITION_TIME_LIMIT);
        assert!(definitions
            .iter()
            .any(|item| item.name == "alpha" && item.valid && item.version == 1));
        assert!(definitions
            .iter()
            .any(|item| item.file == "beta.ts" && !item.valid));
        assert!(definitions
            .iter()
            .any(|item| item.file == "broken.js" && !item.valid));
        assert!(!definitions.iter().any(|item| item.file == ".hidden.js"));
        assert!(!definitions.iter().any(|item| item.name == "dots"));
        assert!(!definitions.iter().any(|item| item.name == "space"));
    }

    #[test]
    fn load_defaults_to_highest_version() {
        let dir = tempfile::tempdir().unwrap();
        write_workflow(dir.path(), "one.js", "deploy", 1);
        write_workflow(dir.path(), "two.js", "deploy", 2);

        assert_eq!(
            load_blocking(dir.path(), "deploy", None, DEFINITION_TIME_LIMIT)
                .unwrap()
                .version,
            2
        );
        assert_eq!(
            load_blocking(dir.path(), "deploy", Some(1), DEFINITION_TIME_LIMIT)
                .unwrap()
                .version,
            1
        );
        assert!(load_blocking(dir.path(), "missing", None, DEFINITION_TIME_LIMIT).is_err());
        // 同一工作流的多个版本同时出现在定义列表中。
        assert_eq!(
            definitions_blocking(dir.path(), DEFINITION_TIME_LIMIT)
                .iter()
                .filter(|item| item.name == "deploy")
                .count(),
            2
        );
    }

    #[test]
    fn parse_definitions_rejects_unknown_syntax_without_panicking() {
        assert!(parse_definitions(
            "workflow('x', {version: 1}, () => 1);",
            DEFINITION_TIME_LIMIT
        )
        .is_ok());
        assert!(parse_definitions("workflow(", DEFINITION_TIME_LIMIT).is_err());
        // 覆盖全局且不注册时语法合法，但定义为空，由 definitions 标记为无效。
        assert!(parse_definitions("globalThis.workflow = 1;", DEFINITION_TIME_LIMIT)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn top_level_infinite_loop_is_rejected() {
        let error = parse_definitions("while (true) {}", Duration::from_millis(100))
            .expect_err("顶层死循环必须被中断");
        assert!(error.contains("超时"), "{error}");
    }

    #[tokio::test]
    async fn pure_js_loop_hits_time_limit() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("moon.db")).await.unwrap();
        let runtime = WorkflowRuntime::with_limits(
            dir.path().to_path_buf(),
            Duration::from_millis(100),
            Duration::from_secs(1),
        );
        let execution = Execution {
            run_id: 1,
            room_id: 1,
            script: LoadedScript {
                name: "spin".to_string(),
                version: 1,
                file: "spin.js".to_string(),
                script_hash: "hash".to_string(),
                source: r#"workflow("spin", { version: 1 }, function () { while (true) {} });"#
                    .to_string(),
            },
            payload: Value::Null,
            store: WorkflowStore::new(db),
            cancel: Arc::new(AtomicBool::new(false)),
            agent: Arc::new(|_: &str, _: AgentCall| Ok(Value::Null)),
        };
        let error = runtime.execute(execution).await.expect_err("超时必须失败");
        assert!(error.message.contains("超时"), "{}", error.message);
    }

    #[tokio::test]
    async fn host_time_is_not_counted_in_js_budget() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("moon.db")).await.unwrap();
        sqlx::query("INSERT INTO rooms (name, workspace_dir, created_at) VALUES ('r', '.', 0)")
            .execute(db.pool())
            .await
            .unwrap();
        let store = WorkflowStore::new(db);
        let run = store
            .create_run(NewWorkflowRun {
                name: "slowagent",
                version: 1,
                script_hash: "hash",
                room_id: 1,
                payload: &Value::Null,
                trigger_id: None,
            })
            .await
            .unwrap();
        let runtime = WorkflowRuntime::with_limits(
            dir.path().to_path_buf(),
            Duration::from_millis(100),
            Duration::from_secs(1),
        );
        let execution = Execution {
            run_id: run.id,
            room_id: 1,
            script: LoadedScript {
                name: "slowagent".to_string(),
                version: 1,
                file: "slowagent.js".to_string(),
                script_hash: "hash".to_string(),
                source: r#"workflow("slowagent", { version: 1 }, function () {
  agent("a", { brief: "慢" });
  const start = Date.now();
  while (Date.now() - start < 60) {}
  return 1;
});"#
                .to_string(),
            },
            payload: Value::Null,
            store,
            cancel: Arc::new(AtomicBool::new(false)),
            agent: Arc::new(|_: &str, _: AgentCall| {
                std::thread::sleep(Duration::from_millis(150));
                Ok(Value::Null)
            }),
        };
        let outcome = runtime
            .execute(execution)
            .await
            .expect("host 时间不应耗尽 JS 预算");
        assert_eq!(outcome.status, ExecutionStatus::Completed);
    }
}
