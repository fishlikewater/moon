//! harness 模型目录查询。
//!
//! 路由只做转发；此处负责 harness 枚举校验、不可用原因和本地配置失败降级。
//! Kimi Code 只读取模型配置，运行适配器仍未实现，message 中明确说明。
//! ZCode 目录在本地模型之后追加启用的 Moon 供应商模型。

use crate::adapters::codex_config::{model_key, read_codex_model_catalog, ReadCodexModelCatalogOptions};
use crate::adapters::kimi_config::{read_kimi_model_catalog, ReadKimiModelCatalogOptions};
use crate::adapters::zcode_config::{
    read_zcode_model_catalog, resolve_zcode_builtin_config_path,
};
use crate::domain::agent::HarnessKind;
use crate::domain::harness::{HarnessModelCatalog, HarnessModelOption};
use crate::domain::provider::{
    moon_prefixed_name, ApiProvider, ProviderProtocol, MOON_PROVIDER_ID_PREFIX,
};

pub fn get_harness_model_catalog(harness: HarnessKind, providers: &[ApiProvider]) -> HarnessModelCatalog {
    match harness {
        HarnessKind::Zcode => {
            let builtin = resolve_zcode_builtin_config_path();
            read_catalog(
                harness,
                || {
                    let mut models =
                        read_zcode_model_catalog(builtin.as_deref()).map_err(|error| error.0)?;
                    append_moon_provider_models(&mut models, providers, &ProviderProtocol::ALL);
                    Ok(models)
                },
                None,
                "ZCode 配置中没有可用模型",
            )
        }
        HarnessKind::Codex => read_catalog(
            harness,
            || {
                // Codex 只支持 OpenAI 兼容供应商（运行期协议校验一致）。
                let mut models = read_codex_model_catalog(ReadCodexModelCatalogOptions {
                    home_dir: None,
                })
                .map_err(|error| error.0)?;
                append_moon_provider_models(&mut models, providers, &[ProviderProtocol::Openai]);
                Ok(models)
            },
            Some("模型列表来自 Codex 本地配置。"),
            "Codex 配置中没有可用模型",
        ),
        HarnessKind::Moder => read_catalog(
            harness,
            || {
                let mut models = Vec::new();
                append_moon_provider_models(&mut models, providers, &ProviderProtocol::ALL);
                Ok(models)
            },
            None,
            "Moder 需要已启用且包含模型的 Moon 供应商",
        ),
        HarnessKind::KimiCode => read_catalog(
            harness,
            || {
                read_kimi_model_catalog(ReadKimiModelCatalogOptions { home_dir: None })
                    .map_err(|error| error.0)
            },
            Some("模型列表来自 Kimi Code 本地配置；Kimi Code 运行适配器尚未实现。"),
            "Kimi 配置中没有可用模型",
        ),
        HarnessKind::Fake => HarnessModelCatalog {
            harness,
            available: false,
            models: Vec::new(),
            message: Some("fake harness 仅用于测试，不使用模型".to_string()),
        },
        HarnessKind::Acp => HarnessModelCatalog {
            harness,
            available: false,
            models: Vec::new(),
            message: Some(
                "自定义 ACP agent 的模型由 agent 侧决定；可在模型配置中手填 model id 留空使用 agent 默认模型。"
                    .to_string(),
            ),
        },
    }
}

/// 把启用的 Moon 供应商模型追加到目录尾部；停用供应商、无模型供应商与协议不在
/// `allowed_protocols` 内的供应商不产生条目（Codex 只接 OpenAI，zcode 双协议）。
///
/// 运行期以 `moon-{providerId}` 作为 provider id 寻址（见 `create_zcode_model_override`）。
fn append_moon_provider_models(
    models: &mut Vec<HarnessModelOption>,
    providers: &[ApiProvider],
    allowed_protocols: &[ProviderProtocol],
) {
    for provider in providers.iter().filter(|p| {
        p.enabled
            && !p.models.is_empty()
            && allowed_protocols.contains(&p.protocol)
    }) {
        let provider_id = format!("{MOON_PROVIDER_ID_PREFIX}{}", provider.id);
        let provider_name = moon_prefixed_name(&provider.name);
        for model in &provider.models {
            models.push(HarnessModelOption {
                key: model_key(&provider_id, &model.id),
                provider_id: provider_id.clone(),
                provider_name: provider_name.clone(),
                model_id: model.id.clone(),
                reasoning_levels: model.reasoning_levels.clone(),
                default_reasoning_level: model.reasoning_levels.first().cloned(),
            });
        }
    }
}

fn read_catalog(
    harness: HarnessKind,
    reader: impl FnOnce() -> Result<Vec<HarnessModelOption>, String>,
    success_message: Option<&str>,
    empty_message: &str,
) -> HarnessModelCatalog {
    match reader() {
        Ok(models) if models.is_empty() => HarnessModelCatalog {
            harness,
            available: false,
            models,
            message: Some(empty_message.to_string()),
        },
        Ok(models) => HarnessModelCatalog {
            harness,
            available: true,
            models,
            message: success_message.map(str::to_string),
        },
        Err(message) => HarnessModelCatalog {
            harness,
            available: false,
            models: Vec::new(),
            message: Some(message),
        },
    }
}
