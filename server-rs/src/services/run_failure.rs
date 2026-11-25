//! 运行失败分类：把 harness 与上游返回的自由文本归到稳定类别。
//!
//! 分类只依赖已有的错误文本与 `AppError` 错误码，不解析 harness 私有日志
//! 格式；无法稳定判定时归 `unknown`，避免给出错误指引。

use crate::domain::run::RunFailureKind;
use crate::error::{AppError, ErrorCode};

/// 按优先级从错误文本推断失败分类。
///
/// 顺序有意为之：上游把鉴权/额度/限流错误包在「未返回回复内容」里时，
/// 根因优先于「输出为空」这类表层描述。
pub fn classify_failure(message: &str) -> RunFailureKind {
    let text = message.to_lowercase();
    let has = |needle: &str| text.contains(needle);

    if has("运行超过") || has("timed out") || has("timeout") || has("超时") {
        return RunFailureKind::Timeout;
    }
    if has("http 429")
        || has("rate limit")
        || has("too many requests")
        || has("限速")
        || has("频率过高")
    {
        return RunFailureKind::RateLimit;
    }
    if has("http 402")
        || has("insufficient quota")
        || has("quota exceeded")
        || has("insufficient_quota")
        || has("余额不足")
        || has("额度不足")
        || has("billing")
    {
        return RunFailureKind::Quota;
    }
    if has("http 401")
        || has("http 403")
        || has("unauthorized")
        || has("forbidden")
        || has("invalid api key")
        || has("invalid_api_key")
        || has("认证失败")
        || has("密钥无效")
    {
        return RunFailureKind::Auth;
    }
    if has("connection refused")
        || has("connection reset")
        || has("broken pipe")
        || has("failed to connect")
        || has("error sending request")
        || has("无法连接")
        || has("连接失败")
    {
        return RunFailureKind::Network;
    }
    if has("http 5")
        || has("bad gateway")
        || has("service unavailable")
        || has("upstream")
        || has("上游错误")
        || has("overloaded")
    {
        return RunFailureKind::Provider;
    }
    if has("供应商不存在")
        || has("已停用")
        || has("未绑定")
        || has("无法应用所选模型")
        || has("提示词分片上限")
        || has("未配置")
        || has("请编辑智能体")
        // zcode 在模型不在自身 Provider Registry 时给出的原文；同一前缀下若
        // 含 app-server 则是启动/写入失败的 harness 根因，留给 harness 分支。
        || (has("设置 zcode 会话模型失败") && !has("app-server"))
        || has("provider registry 中不存在")
    {
        return RunFailureKind::Config;
    }
    if has("无法启动")
        || has("无法写入")
        || has("无法读取")
        || has("退出码")
        || has("会话未返回")
        || has("app-server")
        || has("协议")
    {
        return RunFailureKind::Harness;
    }
    if has("未返回回复内容")
        || has("未返回任何回复内容")
        || has("输出解析失败")
        || has("empty output")
    {
        return RunFailureKind::Output;
    }
    RunFailureKind::Unknown
}

/// 结合错误码与文本分类；参数校验类错误通常意味着配置缺失。
pub fn classify_app_error(error: &AppError) -> RunFailureKind {
    match error.code {
        ErrorCode::HarnessUnsupported | ErrorCode::ValidationFailed => RunFailureKind::Config,
        ErrorCode::Unauthorized | ErrorCode::Forbidden => RunFailureKind::Auth,
        ErrorCode::TooManyRequests => RunFailureKind::RateLimit,
        _ => classify_failure(&error.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(message: &str) -> RunFailureKind {
        classify_failure(message)
    }

    #[test]
    fn classifies_auth_and_quota_before_output() {
        assert_eq!(
            kind("ACP agent「Kimi」未返回回复内容；上游错误：HTTP 401 Unauthorized"),
            RunFailureKind::Auth
        );
        assert_eq!(kind("HTTP 403 Forbidden"), RunFailureKind::Auth);
        assert_eq!(
            kind("HTTP 402 Payment Required: insufficient quota"),
            RunFailureKind::Quota
        );
        assert_eq!(kind("账户余额不足，请充值"), RunFailureKind::Quota);
        assert_eq!(
            kind("HTTP 429 Too Many Requests"),
            RunFailureKind::RateLimit
        );
        assert_eq!(kind("触发限速，请稍后重试"), RunFailureKind::RateLimit);
    }

    #[test]
    fn classifies_runtime_and_transport_failures() {
        assert_eq!(
            kind("运行超过 1800 秒未结束，已终止；可在设置页调整「运行总时长上限」（0 表示不限制）"),
            RunFailureKind::Timeout
        );
        assert_eq!(
            kind("error sending request: connection refused"),
            RunFailureKind::Network
        );
        assert_eq!(kind("无法连接上游服务"), RunFailureKind::Network);
        assert_eq!(
            kind("HTTP 502 Bad Gateway"),
            RunFailureKind::Provider
        );
        assert_eq!(kind("上游错误：服务不可用"), RunFailureKind::Provider);
    }

    #[test]
    fn classifies_config_harness_and_output() {
        assert_eq!(
            kind("模型供应商「9router」已停用，请启用该供应商或编辑智能体更换"),
            RunFailureKind::Config
        );
        assert_eq!(
            kind("智能体未绑定自定义 ACP agent，请编辑智能体后重新选择"),
            RunFailureKind::Config
        );
        assert_eq!(
            kind("无法启动 zcode app-server（程序 zcode）：os error 2"),
            RunFailureKind::Harness
        );
        assert_eq!(kind("zcode 运行失败（退出码 1）"), RunFailureKind::Harness);
        assert_eq!(
            kind("harness 未返回任何回复内容"),
            RunFailureKind::Output
        );
        assert_eq!(kind("输出解析失败：缺少 JSON"), RunFailureKind::Output);
    }

    #[test]
    fn classifies_zcode_model_registry_errors_as_config() {
        // 真机走查得到的 zcode 原文：模型不在它自己的 Provider Registry 里。
        assert_eq!(
            kind("设置 zcode 会话模型失败：Provider Registry 中不存在 Model: [object Object]"),
            RunFailureKind::Config
        );
        assert_eq!(
            kind("provider registry 中不存在 model: gpt-x"),
            RunFailureKind::Config
        );
        assert_eq!(kind("设置 zcode 会话模型失败"), RunFailureKind::Config);
        // 同一调用前缀下的 harness 根因不能被配置类吞掉。
        assert_eq!(
            kind("设置 zcode 会话模型失败：zcode app-server 在响应前退出"),
            RunFailureKind::Harness
        );
        assert_eq!(
            kind("设置 zcode 会话模型失败：写入 zcode app-server 失败"),
            RunFailureKind::Harness
        );
        assert_eq!(kind("something odd happened"), RunFailureKind::Unknown);
    }

    #[test]
    fn unknown_when_nothing_matches() {
        assert_eq!(kind(""), RunFailureKind::Unknown);
        assert_eq!(kind("something odd happened"), RunFailureKind::Unknown);
    }

    #[test]
    fn app_error_codes_map_to_config() {
        let unsupported = AppError::harness_unsupported("不支持");
        assert_eq!(classify_app_error(&unsupported), RunFailureKind::Config);
        let validation = AppError::validation("智能体未绑定自定义 ACP agent");
        assert_eq!(classify_app_error(&validation), RunFailureKind::Config);
        let failed = AppError::harness_run_failed("HTTP 429 Too Many Requests");
        assert_eq!(classify_app_error(&failed), RunFailureKind::RateLimit);
    }

    #[test]
    fn app_error_auth_and_limit_codes_map_directly() {
        assert_eq!(
            classify_app_error(&AppError::unauthorized("缺少凭据")),
            RunFailureKind::Auth
        );
        assert_eq!(
            classify_app_error(&AppError::forbidden("来源不允许")),
            RunFailureKind::Auth
        );
        assert_eq!(
            classify_app_error(&AppError::too_many_requests("稍后重试")),
            RunFailureKind::RateLimit
        );
    }
}
