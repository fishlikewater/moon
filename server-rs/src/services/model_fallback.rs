//! 模型候选链：配置归一化、候选合并与换路分类判断。
//!
//! 本模块只做纯配置与分类判断，不读写数据库、不依赖运行状态；运行循环
//! 负责在确认尚未产生可见输出/工具/审批后调用这些函数完成一次换路。

use serde_json::{Map, Value};

use crate::domain::agent::ModelConfig;
use crate::domain::run::RunFailureKind;
use crate::error::{AppError, AppResult};

/// v1 最多允许一个候选模型。
pub const MAX_FALLBACKS: usize = 1;
/// 候选模型 id 最大字符数。
const MODEL_MAX_CHARS: usize = 200;

/// 校验并归一化 `model_config.fallbacks`。
///
/// - 缺失、`null` 与空数组合法，并移除该键；
/// - 数组最多一个元素，元素必须是对象；
/// - `model` 必须是非空字符串（trim 后 ≤200 字符），写回归一化后的值；
/// - `reasoningLevel` / `providerId` / `sessionMode` 若存在必须是字符串；
/// - `apiProviderId` 若存在必须是整数；
/// - 禁止候选再携带 `fallbacks`（不支持多级换路）；
/// - 候选模型不得与主模型同名（trim 后比较）。
pub fn normalize_fallbacks(config: &mut ModelConfig) -> AppResult<()> {
    let Some(value) = config.get("fallbacks").cloned() else {
        return Ok(());
    };
    match value {
        Value::Null => {
            config.remove("fallbacks");
            Ok(())
        }
        Value::Array(items) => {
            if items.is_empty() {
                config.remove("fallbacks");
                return Ok(());
            }
            if items.len() > MAX_FALLBACKS {
                return Err(AppError::validation(format!(
                    "模型候选（fallbacks）最多支持 {MAX_FALLBACKS} 个"
                )));
            }
            let primary_model = config
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|model| !model.is_empty());
            let mut normalized = Vec::with_capacity(items.len());
            for item in items {
                let Value::Object(mut candidate) = item else {
                    return Err(AppError::validation(
                        "模型候选（fallbacks）的每一项必须是对象",
                    ));
                };
                normalize_candidate(&mut candidate, primary_model)?;
                normalized.push(Value::Object(candidate));
            }
            config.insert("fallbacks".to_string(), Value::Array(normalized));
            Ok(())
        }
        _ => Err(AppError::validation("模型候选（fallbacks）必须是数组")),
    }
}

fn normalize_candidate(
    candidate: &mut Map<String, Value>,
    primary_model: Option<&str>,
) -> AppResult<()> {
    if candidate.contains_key("fallbacks") {
        return Err(AppError::validation(
            "模型候选（fallbacks）不支持嵌套 fallbacks",
        ));
    }
    let model = candidate
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .ok_or_else(|| AppError::validation("模型候选缺少非空 model"))?;
    if model.chars().count() > MODEL_MAX_CHARS {
        return Err(AppError::validation(format!(
            "模型候选 model 不能超过 {MODEL_MAX_CHARS} 字符"
        )));
    }
    if primary_model == Some(model) {
        return Err(AppError::validation(
            "模型候选不能与主模型使用同一个 model",
        ));
    }
    candidate.insert("model".to_string(), Value::String(model.to_string()));

    for key in ["reasoningLevel", "providerId", "sessionMode"] {
        if let Some(value) = candidate.get(key) {
            if !value.is_string() {
                return Err(AppError::validation(format!(
                    "模型候选字段 {key} 必须是字符串"
                )));
            }
        }
    }
    if let Some(value) = candidate.get("apiProviderId") {
        if value.as_i64().is_none() {
            return Err(AppError::validation(
                "模型候选字段 apiProviderId 必须是整数",
            ));
        }
    }
    Ok(())
}

/// 从主配置派生候选模型配置：清空主模型的 model/reasoningLevel/providerId，
/// 再合并候选覆盖；保留 sessionMode/apiProviderId/bin 等其余键。
///
/// 未配置候选或候选结构非法时返回 `None`，运行循环据此不重试。
pub fn fallback_config(primary: &ModelConfig) -> Option<ModelConfig> {
    let candidate = primary
        .get("fallbacks")?
        .as_array()?
        .first()?
        .as_object()?;
    let mut merged = primary.clone();
    merged.remove("model");
    merged.remove("reasoningLevel");
    merged.remove("providerId");
    merged.remove("fallbacks");
    for (key, value) in candidate {
        merged.insert(key.clone(), value.clone());
    }
    Some(merged)
}

/// 运行尝试展示用模型标签：取 `model` 字段 trim 后的非空值。
pub fn model_label(config: &Option<ModelConfig>) -> Option<String> {
    config
        .as_ref()
        .and_then(|config| config.get("model"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .map(str::to_string)
}

/// 只有额度、鉴权、超时与上游 5xx 可换路；限流、网络、配置、harness、
/// 输出解析等失败保持原语义，避免重复副作用或掩盖真实问题。
pub fn should_switch(kind: RunFailureKind) -> bool {
    matches!(
        kind,
        RunFailureKind::Quota
            | RunFailureKind::Auth
            | RunFailureKind::Timeout
            | RunFailureKind::Provider
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(value: Value) -> ModelConfig {
        value.as_object().expect("object").clone()
    }

    fn normalize(value: Value) -> AppResult<ModelConfig> {
        let mut config = config(value);
        normalize_fallbacks(&mut config)?;
        Ok(config)
    }

    #[test]
    fn accepts_one_candidate_and_trims_model() {
        let config = normalize(json!({
            "model": "primary",
            "reasoningLevel": "high",
            "fallbacks": [{ "model": "  backup  ", "reasoningLevel": "low" }]
        }))
        .expect("valid fallback");
        let fallbacks = config["fallbacks"].as_array().expect("array");
        assert_eq!(fallbacks.len(), 1);
        assert_eq!(fallbacks[0]["model"], "backup");
        assert_eq!(fallbacks[0]["reasoningLevel"], "low");
    }

    #[test]
    fn removes_empty_array_and_null() {
        let config = normalize(json!({ "model": "primary", "fallbacks": [] })).expect("empty");
        assert!(!config.contains_key("fallbacks"));
        let config = normalize(json!({ "model": "primary", "fallbacks": null })).expect("null");
        assert!(!config.contains_key("fallbacks"));
    }

    #[test]
    fn rejects_non_array() {
        let error = normalize(json!({ "model": "primary", "fallbacks": "backup" })).unwrap_err();
        assert_eq!(error.code, crate::error::ErrorCode::ValidationFailed);
    }

    #[test]
    fn rejects_non_object_item() {
        let error = normalize(json!({ "model": "primary", "fallbacks": ["backup"] })).unwrap_err();
        assert_eq!(error.code, crate::error::ErrorCode::ValidationFailed);
    }

    #[test]
    fn rejects_missing_empty_and_too_long_model() {
        for fallback in [
            json!({ "reasoningLevel": "low" }),
            json!({ "model": "   " }),
            json!({ "model": "x".repeat(MODEL_MAX_CHARS + 1) }),
        ] {
            let error = normalize(json!({ "model": "primary", "fallbacks": [fallback] }))
                .unwrap_err();
            assert_eq!(error.code, crate::error::ErrorCode::ValidationFailed);
        }
    }

    #[test]
    fn rejects_nested_fallbacks() {
        let error = normalize(json!({
            "model": "primary",
            "fallbacks": [{ "model": "backup", "fallbacks": [] }]
        }))
        .unwrap_err();
        assert_eq!(error.code, crate::error::ErrorCode::ValidationFailed);
    }

    #[test]
    fn rejects_same_model_after_trim() {
        let error = normalize(json!({
            "model": "primary",
            "fallbacks": [{ "model": " primary " }]
        }))
        .unwrap_err();
        assert_eq!(error.code, crate::error::ErrorCode::ValidationFailed);
    }

    #[test]
    fn rejects_more_than_one_candidate() {
        let error = normalize(json!({
            "model": "primary",
            "fallbacks": [{ "model": "a" }, { "model": "b" }]
        }))
        .unwrap_err();
        assert_eq!(error.code, crate::error::ErrorCode::ValidationFailed);
    }

    #[test]
    fn rejects_wrong_field_types() {
        for fallback in [
            json!({ "model": "backup", "reasoningLevel": 1 }),
            json!({ "model": "backup", "providerId": 1 }),
            json!({ "model": "backup", "sessionMode": false }),
            json!({ "model": "backup", "apiProviderId": "1" }),
        ] {
            let error = normalize(json!({ "model": "primary", "fallbacks": [fallback] }))
                .unwrap_err();
            assert_eq!(error.code, crate::error::ErrorCode::ValidationFailed);
        }
    }

    #[test]
    fn fallback_config_clears_primary_model_fields_and_merges_candidate() {
        let primary = config(json!({
            "model": "primary",
            "reasoningLevel": "high",
            "providerId": "p1",
            "sessionMode": "default",
            "apiProviderId": 7,
            "bin": "/usr/bin/agent",
            "fallbacks": [{
                "model": "backup",
                "reasoningLevel": "low",
                "providerId": "p2"
            }]
        }));
        let merged = fallback_config(&primary).expect("candidate");
        assert_eq!(merged["model"], "backup");
        assert_eq!(merged["reasoningLevel"], "low");
        assert_eq!(merged["providerId"], "p2");
        assert_eq!(merged["sessionMode"], "default");
        assert_eq!(merged["apiProviderId"], 7);
        assert_eq!(merged["bin"], "/usr/bin/agent");
        assert!(!merged.contains_key("fallbacks"));
    }

    #[test]
    fn fallback_config_without_candidate_returns_none() {
        assert_eq!(fallback_config(&config(json!({ "model": "primary" }))), None);
        assert_eq!(
            fallback_config(&config(json!({ "model": "primary", "fallbacks": [] }))),
            None
        );
    }

    #[test]
    fn model_label_trims_and_ignores_blank() {
        assert_eq!(
            model_label(&Some(config(json!({ "model": "  m1  " })))),
            Some("m1".to_string())
        );
        assert_eq!(model_label(&Some(config(json!({ "model": "  " })))), None);
        assert_eq!(model_label(&None), None);
    }

    #[test]
    fn should_switch_only_for_retryable_failures() {
        for kind in [
            RunFailureKind::Quota,
            RunFailureKind::Auth,
            RunFailureKind::Timeout,
            RunFailureKind::Provider,
        ] {
            assert!(should_switch(kind), "{kind:?} 应可换路");
        }
        for kind in [
            RunFailureKind::RateLimit,
            RunFailureKind::Network,
            RunFailureKind::Config,
            RunFailureKind::Harness,
            RunFailureKind::Output,
            RunFailureKind::Interrupted,
            RunFailureKind::Unknown,
        ] {
            assert!(!should_switch(kind), "{kind:?} 不应换路");
        }
    }
}
