//! harness 适配器统一接口与工厂。

pub mod acp;
pub mod acp_diagnostics;
pub mod acp_preflight;
pub mod acp_provider;
pub mod codex;
pub mod codex_config;
pub mod fake;
pub mod frame_recording;
pub mod harness_config_error;
pub mod kimi_config;
pub mod locate;
pub mod moder;
pub mod types;
pub mod zcode;
pub mod zcode_app_server;
pub mod zcode_config;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::domain::agent::{Agent, HarnessKind};
use crate::error::{AppError, AppResult};
use crate::store::{ApiProviderStore, CustomHarnessStore};

pub use crate::domain::run_event::RunInput;
pub use acp::AcpAdapter;
pub use codex::CodexAdapter;
pub use fake::{FakeHarnessAdapter, FakeScript};
pub use moder::ModerAdapter;
pub use types::{EventStream, HarnessAdapter};
pub use zcode::ZcodeAdapter;

/// 执行器运行注入的 Moon 环境变量；普通运行返回空集合。
pub fn moon_env_pairs(input: &RunInput) -> Vec<(&'static str, String)> {
    input
        .moon
        .as_ref()
        .map(|moon| moon.env_pairs())
        .unwrap_or_default()
}

/// 适配器工厂；测试通过它注入脚本化 fake 适配器。
pub type AdapterFactory = Arc<dyn Fn(&Agent) -> AppResult<Arc<dyn HarnessAdapter>> + Send + Sync>;

/// 默认工厂：`acp` 按注册表定义构造 `AcpAdapter`（携带供应商 store 以便
/// spawn 注入 env），其余按内置枚举创建。
pub fn default_adapter_factory(
    custom_harnesses: CustomHarnessStore,
    api_providers: ApiProviderStore,
) -> AdapterFactory {
    Arc::new(move |agent: &Agent| match agent.harness {
        HarnessKind::Acp => Ok(Arc::new(AcpAdapter::new(
            custom_harnesses.clone(),
            api_providers.clone(),
            agent.custom_harness_id,
        )) as Arc<dyn HarnessAdapter>),
        HarnessKind::Zcode => Ok(Arc::new(ZcodeAdapter::new(Some(
            api_providers.clone(),
        ))) as Arc<dyn HarnessAdapter>),
        HarnessKind::Codex => Ok(Arc::new(CodexAdapter::new(Some(
            api_providers.clone(),
        ))) as Arc<dyn HarnessAdapter>),
        HarnessKind::Moder => Ok(Arc::new(ModerAdapter::new(Some(api_providers.clone())))
            as Arc<dyn HarnessAdapter>),
        _ => create_adapter(agent.harness),
    })
}

/// 按 harness 枚举创建适配器；`kimi-code` / `acp` 明确失败，不返回静默空实现。
///
/// `acp` 的实际创建由 `lib.rs` 的默认工厂承担：它按智能体的
/// `custom_harness_id` ACP 注册表取定义并构造 `AcpAdapter`；`zcode` / `codex`
/// 的供应商注册表同样由默认工厂注入（`create_adapter` 无注册表，Moon 供应商
/// 模型不可用）。这里只保留枚举穷举分支，直接调用时给出可操作错误指引。
pub fn create_adapter(harness: HarnessKind) -> AppResult<Arc<dyn HarnessAdapter>> {
    match harness {
        HarnessKind::Zcode => Ok(Arc::new(ZcodeAdapter::new(None))),
        HarnessKind::Codex => Ok(Arc::new(CodexAdapter::new(None))),
        HarnessKind::Moder => Ok(Arc::new(ModerAdapter::new(None))),
        HarnessKind::Fake => Ok(Arc::new(FakeHarnessAdapter::empty())),
        HarnessKind::Acp => Err(AppError::harness_unsupported(
            "acp harness 需要绑定自定义 ACP agent，请重新保存智能体或检查注册表",
        )),
        HarnessKind::KimiCode => Err(AppError::harness_unsupported(
            "暂不支持的 harness：kimi-code",
        )),
    }
}

/// 解析 Moon 供应商 selection：`moon-` 前缀 id 时从注册表查供应商。
///
/// 内置 zcode/codex 共用；供应商缺失或已停用都返回可操作错误，运行在 spawn 前终止。
pub(crate) async fn resolve_moon_provider(
    providers: Option<&ApiProviderStore>,
    selection: Option<&zcode_config::ZcodeModelSelection>,
) -> AppResult<Option<crate::domain::provider::ApiProvider>> {
    use crate::domain::provider::{is_moon_provider_id, MOON_PROVIDER_ID_PREFIX};

    let Some(selection) = selection else {
        return Ok(None);
    };
    if !is_moon_provider_id(&selection.provider_id) {
        return Ok(None);
    }
    let Some(providers) = providers else {
        return Err(AppError::harness_run_failed(
            "所选模型来自 Moon 供应商，但当前运行环境未接入供应商注册表；请升级 Moon 后重试",
        ));
    };
    let raw = selection
        .provider_id
        .trim_start_matches(MOON_PROVIDER_ID_PREFIX);
    let provider_id: i64 = raw.parse().map_err(|_| {
        AppError::harness_run_failed(format!(
            "Moon 供应商模型选择无效：{raw}；请编辑智能体重新选择模型"
        ))
    })?;
    let provider = providers
        .get_by_id(provider_id)
        .await?
        .ok_or_else(|| {
            AppError::harness_run_failed(
                "所选模型来自 Moon 供应商，但该供应商已不存在；请编辑智能体重新选择模型",
            )
        })?;
    if !provider.enabled {
        return Err(AppError::harness_run_failed(format!(
            "所选模型来自已停用的 Moon 供应商「{}」；请重新启用该供应商或更换模型",
            provider.name
        )));
    }
    Ok(Some(provider))
}

/// harness 专用的可执行文件覆盖键（写入 modelConfig）；其他 harness 返回 None。
pub fn bin_config_key(harness: HarnessKind) -> Option<&'static str> {
    match harness {
        HarnessKind::Zcode => Some("zcodeBin"),
        HarnessKind::Codex => Some("codexBin"),
        _ => None,
    }
}

pub(crate) const STDERR_TAIL_LIMIT: usize = 1000;

/// 运行总时长默认上限：30 分钟；`MOON_RUN_TIMEOUT_SECS=0` 可关闭。
pub const DEFAULT_RUN_TIMEOUT_SECS: u64 = 1800;

/// 解析 `MOON_RUN_TIMEOUT_SECS`：未设置/空白用默认值，0 表示不限制。
pub fn parse_run_timeout(raw: Option<&str>) -> AppResult<Option<Duration>> {
    let Some(value) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(Some(Duration::from_secs(DEFAULT_RUN_TIMEOUT_SECS)));
    };
    let seconds: u64 = value.parse().map_err(|_| {
        AppError::validation(format!("MOON_RUN_TIMEOUT_SECS 不是合法秒数：{value}"))
    })?;
    Ok((seconds > 0).then(|| Duration::from_secs(seconds)))
}

/// 运行期读取超时配置；解析失败回退默认（启动期由 `Config` 校验）。
///
/// 已不再作为运行时来源：`runTimeoutSecs` 进入设置库后，这里只在设置键
/// 缺失时派生初始默认值（见 `domain::settings::initial_run_timeout_secs`）。
pub fn run_timeout_from_env() -> Option<Duration> {
    let raw = std::env::var("MOON_RUN_TIMEOUT_SECS").ok();
    parse_run_timeout(raw.as_deref()).unwrap_or(Some(Duration::from_secs(DEFAULT_RUN_TIMEOUT_SECS)))
}

/// 运行时钟：累计等待人工审批的暂停时长，暂停期间不计入运行上限。
#[derive(Debug, Default)]
pub struct RunClock {
    state: std::sync::Mutex<PauseState>,
}

#[derive(Debug, Default)]
struct PauseState {
    paused: Duration,
    active_since: Option<Instant>,
    depth: usize,
}

impl RunClock {
    pub fn new() -> Self {
        Self::default()
    }

    /// 开始一段暂停；返回的 guard 在 drop 时结束暂停。
    pub fn pause(&self) -> PauseGuard<'_> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.depth += 1;
        if state.depth == 1 {
            state.active_since = Some(Instant::now());
        }
        drop(state);
        PauseGuard { clock: self }
    }

    fn paused(&self) -> Duration {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.paused
            + state
                .active_since
                .map(|since| since.elapsed())
                .unwrap_or_default()
    }

    fn resume(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.depth = state.depth.saturating_sub(1);
        if state.depth == 0 {
            if let Some(since) = state.active_since.take() {
                state.paused += since.elapsed();
            }
        }
    }
}

pub struct PauseGuard<'a> {
    clock: &'a RunClock,
}

/// 取消检查间隔；与运行总时长上限共用同一轮询节奏。
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(250);

impl Drop for PauseGuard<'_> {
    fn drop(&mut self) {
        self.clock.resume();
    }
}

/// 用总时长上限包裹一次协议运行；等待人工审批的暂停时间不计入上限。
///
/// 传入取消标志时每 250ms 检查一次；命中后立即结束等待，调用方随后终止子进程。
pub(crate) async fn with_run_timeout<F, T>(
    timeout: Option<Duration>,
    cancel: Option<&AtomicBool>,
    clock: &RunClock,
    future: F,
) -> AppResult<T>
where
    F: std::future::Future<Output = AppResult<T>>,
{
    let Some(limit) = timeout else {
        let Some(cancel) = cancel else {
            return future.await;
        };
        tokio::pin!(future);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(AppError::harness_run_failed("运行已停止"));
            }
            tokio::select! {
                result = &mut future => return result,
                _ = tokio::time::sleep(CANCEL_POLL_INTERVAL) => {}
            }
        }
    };
    let started = Instant::now();
    tokio::pin!(future);
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(AppError::harness_run_failed("运行已停止"));
        }
        let elapsed = started.elapsed().saturating_sub(clock.paused());
        if elapsed >= limit {
            return Err(AppError::harness_run_failed(format!(
                "运行超过 {} 秒未结束，已终止；可在设置页调整「运行总时长上限」（0 表示不限制）",
                limit.as_secs()
            )));
        }
        let remaining = limit - elapsed;
        let tick = remaining
            .min(CANCEL_POLL_INTERVAL)
            .max(Duration::from_millis(1));
        tokio::select! {
            result = &mut future => return result,
            _ = tokio::time::sleep(tick) => {}
        }
    }
}

/// fallback：没有原生 system prompt 通道的适配器，只在会话尚未持有 system prompt
/// 时把它前置到本轮 prompt；已投递的复用会话保持原样，避免重复占用上下文。
pub(crate) fn merge_system_prompt(
    prompt: &str,
    system_prompt: Option<&str>,
    delivered: bool,
) -> String {
    match (system_prompt, delivered) {
        (Some(system_prompt), false) if !system_prompt.trim().is_empty() => {
            format!("{system_prompt}\n\n{prompt}")
        }
        _ => prompt.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_system_prompt_only_prepends_before_delivery() {
        assert_eq!(
            merge_system_prompt("当前指令", Some("系统人设"), false),
            "系统人设\n\n当前指令"
        );
        assert_eq!(
            merge_system_prompt("当前指令", Some("系统人设"), true),
            "当前指令"
        );
        assert_eq!(merge_system_prompt("当前指令", None, false), "当前指令");
        assert_eq!(
            merge_system_prompt("当前指令", Some("   "), false),
            "当前指令"
        );
    }

    #[test]
    fn parse_run_timeout_defaults_and_bounds() {
        assert_eq!(
            parse_run_timeout(None).unwrap(),
            Some(Duration::from_secs(DEFAULT_RUN_TIMEOUT_SECS))
        );
        assert_eq!(
            parse_run_timeout(Some("  ")).unwrap(),
            Some(Duration::from_secs(DEFAULT_RUN_TIMEOUT_SECS))
        );
        assert_eq!(parse_run_timeout(Some("0")).unwrap(), None);
        assert_eq!(
            parse_run_timeout(Some("90")).unwrap(),
            Some(Duration::from_secs(90))
        );
        assert!(parse_run_timeout(Some("-1")).is_err());
        assert!(parse_run_timeout(Some("abc")).is_err());
    }

    #[tokio::test]
    async fn with_run_timeout_reports_limit_and_termination() {
        let clock = RunClock::new();
        let error = with_run_timeout(Some(Duration::from_millis(20)), None, &clock, async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(())
        })
        .await
        .expect_err("超时应返回错误");

        assert!(
            error.message.contains("运行超过 0 秒未结束"),
            "文案应包含配置的上限：{}",
            error.message
        );
        assert!(
            error.message.contains("已终止"),
            "文案应说明已终止：{}",
            error.message
        );
    }

    #[tokio::test]
    async fn with_run_timeout_excludes_paused_time() {
        let clock = RunClock::new();
        let result = with_run_timeout(Some(Duration::from_millis(150)), None, &clock, async {
            let pause = clock.pause();
            tokio::time::sleep(Duration::from_millis(400)).await;
            drop(pause);
            Ok(())
        })
        .await;
        assert!(result.is_ok(), "暂停期间的等待不应计入运行上限");

        let clock = RunClock::new();
        let error = with_run_timeout(Some(Duration::from_millis(150)), None, &clock, async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            Ok(())
        })
        .await
        .expect_err("未暂停时同样时长必须超时");
        assert!(error.message.contains("运行超过"), "{}", error.message);
    }

    #[tokio::test]
    async fn with_run_timeout_stops_on_cancel() {
        let clock = RunClock::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            flag.store(true, Ordering::Relaxed);
        });

        let started = Instant::now();
        let error = with_run_timeout(None, Some(cancel.as_ref()), &clock, async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(())
        })
        .await
        .expect_err("取消后应结束等待");

        assert!(started.elapsed() < Duration::from_secs(1), "取消应立即生效");
        assert!(error.message.contains("运行已停止"), "{}", error.message);
    }

    /// 生产默认配置带有总时长上限（1800 秒）；取消必须在等待上限前生效，
    /// 否则适配器会保留子进程直到超时。该分支与 `timeout=None` 分开覆盖。
    #[tokio::test]
    async fn with_run_timeout_stops_on_cancel_with_limit() {
        let clock = RunClock::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            flag.store(true, Ordering::Relaxed);
        });

        let started = Instant::now();
        let error = with_run_timeout(
            Some(Duration::from_secs(30)),
            Some(cancel.as_ref()),
            &clock,
            async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Ok(())
            },
        )
        .await
        .expect_err("有总时长上限时取消也必须结束等待");

        assert!(started.elapsed() < Duration::from_secs(1), "取消应立即生效");
        assert!(error.message.contains("运行已停止"), "{}", error.message);
    }
}

/// 用完即删的临时目录/文件载体；`Drop` 时尽力清理，失败静默。
pub(crate) struct Cleanup {
    path: Option<PathBuf>,
}

impl Cleanup {
    pub(crate) fn none() -> Self {
        Self { path: None }
    }

    pub(crate) fn directory(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    pub(crate) fn path(&self) -> Option<&PathBuf> {
        self.path.as_ref()
    }

    pub(crate) fn run(&mut self) {
        let Some(path) = self.path.take() else {
            return;
        };
        for attempt in 0..5 {
            match std::fs::remove_dir_all(&path) {
                Ok(()) => return,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) if attempt < 4 => std::thread::sleep(std::time::Duration::from_millis(50)),
                Err(_) => return,
            }
        }
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        self.run();
    }
}

/// 创建唯一临时目录；不做密码学随机，只需进程内不冲突。
pub(crate) fn unique_temp_dir(prefix: &str) -> std::io::Result<PathBuf> {
    unique_temp_dir_in(&std::env::temp_dir(), prefix)
}

pub(crate) fn unique_temp_dir_in(base: &std::path::Path, prefix: &str) -> std::io::Result<PathBuf> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    for _ in 0..100 {
        let suffix = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = base.join(format!("{prefix}{}-{suffix}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "无法创建唯一临时目录",
    ))
}

pub(crate) fn tail(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= STDERR_TAIL_LIMIT {
        return text.to_string();
    }
    chars[chars.len() - STDERR_TAIL_LIMIT..].iter().collect()
}

/// 按字符截断并追加省略号；用于把长输入塞进交互详情。
pub(crate) fn truncate_text(text: &str, limit: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= limit {
        return text.to_string();
    }
    let mut truncated: String = chars[..limit].iter().collect();
    truncated.push('…');
    truncated
}

/// 把常见 spawn 失败翻译成可读中文；未知错误返回 None。
pub(crate) fn describe_spawn_failure(error: &std::io::Error, harness: &str) -> Option<String> {
    match error.kind() {
        std::io::ErrorKind::NotFound => Some(format!(
            "未找到可执行的 {harness}：请检查智能体配置中的 {harness}Bin，或确认已安装"
        )),
        std::io::ErrorKind::PermissionDenied => Some(format!(
            "没有权限执行 {harness}：请检查可执行文件路径与文件权限"
        )),
        _ => None,
    }
}
