//! harness 运行时能力声明。
//!
//! 声明描述 harness 能做什么，不描述 Moon 当前已经实现了哪种交互：
//! 内置 harness 使用与适配器行为一致的静态真值表，ACP 由最近一次探测
//! 快照推导。后续人工审批、插话与远程访问按这里的声明决定降级方式。

use serde::{Deserialize, Serialize};

use crate::domain::agent::HarnessKind;
use crate::domain::harness::AcpCapabilities;

/// 一个 harness 的运行时能力集合；字段语义固定，不复用同一个布尔值
/// 表达两件事。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HarnessCapabilities {
    /// 能否在已有 harness 会话上继续（resume 或 session/load）。
    pub resume: bool,
    /// 能否经独立通道传 system prompt；false 时并入首条 prompt。
    pub native_system_prompt: bool,
    /// 协议是否支持运行中的反向审批请求。
    pub interactive_approval: bool,
    /// 能否表达房间的 plan/auto/full 权限模式。
    pub permission_modes: bool,
    /// 能否由 Moon 选择模型。
    pub model_selection: bool,
    /// 能否由 Moon 设置思考等级。
    pub reasoning_levels: bool,
    /// 能否把主目录之外的附加目录交给 agent。
    pub additional_directories: bool,
}

impl HarnessCapabilities {
    /// 内置 harness 的静态声明。
    ///
    /// zcode 默认走 app-server：支持恢复、权限模式、模型/思考等级，
    /// 系统提示并入 prompt；Moder Core 支持原生系统上下文、反向审批与附加目录；
    /// codex exec 没有反向审批通道与附加目录；kimi-code 仅保留兼容；fake 只透传会话 id。
    pub fn for_builtin(kind: HarnessKind) -> Self {
        match kind {
            HarnessKind::Zcode => Self {
                resume: true,
                native_system_prompt: false,
                interactive_approval: true,
                permission_modes: true,
                model_selection: true,
                reasoning_levels: true,
                additional_directories: false,
            },
            HarnessKind::Codex => Self {
                resume: true,
                native_system_prompt: true,
                interactive_approval: false,
                permission_modes: true,
                model_selection: true,
                reasoning_levels: true,
                additional_directories: false,
            },
            HarnessKind::Moder => Self {
                resume: true,
                native_system_prompt: true,
                interactive_approval: true,
                permission_modes: true,
                model_selection: true,
                reasoning_levels: false,
                additional_directories: true,
            },
            HarnessKind::KimiCode => Self::default(),
            HarnessKind::Fake => Self {
                resume: true,
                ..Self::default()
            },
            // 未绑定具体 agent 时的基线：ACP 协议恒有反向审批与附加目录，
            // 其余能力必须由探测快照宣告。
            HarnessKind::Acp => Self {
                interactive_approval: true,
                additional_directories: true,
                ..Self::default()
            },
        }
    }

    /// ACP 声明：人工审批与附加目录恒支持，其余按探测快照推导。
    ///
    /// 未探测或探测失败时不臆测：恢复会话与原生系统提示保持 false。
    pub fn for_acp(snapshot: Option<&AcpCapabilities>) -> Self {
        let baseline = Self::for_builtin(HarnessKind::Acp);
        let Some(snapshot) = snapshot else {
            return baseline;
        };
        Self {
            resume: snapshot.load_session,
            native_system_prompt: snapshot.native_system_prompt,
            interactive_approval: baseline.interactive_approval,
            permission_modes: !snapshot.modes.is_empty(),
            model_selection: !snapshot.models.is_empty() || snapshot.model_option().is_some(),
            reasoning_levels: snapshot.reasoning_option().is_some(),
            additional_directories: baseline.additional_directories,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::harness::{AcpConfigChoice, AcpConfigOption, AcpMode, AcpModelOption};

    #[test]
    fn builtin_truth_table() {
        assert_eq!(
            HarnessCapabilities::for_builtin(HarnessKind::Moder),
            HarnessCapabilities {
                resume: true,
                native_system_prompt: true,
                interactive_approval: true,
                permission_modes: true,
                model_selection: true,
                reasoning_levels: false,
                additional_directories: true,
            }
        );
        assert_eq!(
            HarnessCapabilities::for_builtin(HarnessKind::Zcode),
            HarnessCapabilities {
                resume: true,
                native_system_prompt: false,
                interactive_approval: true,
                permission_modes: true,
                model_selection: true,
                reasoning_levels: true,
                additional_directories: false,
            }
        );
        assert_eq!(
            HarnessCapabilities::for_builtin(HarnessKind::Codex),
            HarnessCapabilities {
                resume: true,
                native_system_prompt: true,
                interactive_approval: false,
                permission_modes: true,
                model_selection: true,
                reasoning_levels: true,
                additional_directories: false,
            }
        );
        assert_eq!(
            HarnessCapabilities::for_builtin(HarnessKind::KimiCode),
            HarnessCapabilities::default()
        );
        assert_eq!(
            HarnessCapabilities::for_builtin(HarnessKind::Fake),
            HarnessCapabilities {
                resume: true,
                ..HarnessCapabilities::default()
            }
        );
        assert_eq!(
            HarnessCapabilities::for_builtin(HarnessKind::Acp),
            HarnessCapabilities {
                interactive_approval: true,
                additional_directories: true,
                ..HarnessCapabilities::default()
            }
        );
    }

    #[test]
    fn acp_derivation_uses_declared_values() {
        let snapshot = AcpCapabilities {
            models: vec![AcpModelOption {
                value: "m1".to_string(),
                name: "Model 1".to_string(),
            }],
            modes: vec![AcpMode {
                id: "plan".to_string(),
                name: "Plan".to_string(),
            }],
            config_options: vec![AcpConfigOption {
                id: "thought_level".to_string(),
                name: "思考等级".to_string(),
                category: Some("reasoning".to_string()),
                option_type: Some("select".to_string()),
                current_value: None,
                options: vec![AcpConfigChoice {
                    value: "high".to_string(),
                    name: "High".to_string(),
                }],
            }],
            load_session: true,
            native_system_prompt: true,
            ..AcpCapabilities::default()
        };

        assert_eq!(
            HarnessCapabilities::for_acp(Some(&snapshot)),
            HarnessCapabilities {
                resume: true,
                native_system_prompt: true,
                interactive_approval: true,
                permission_modes: true,
                model_selection: true,
                reasoning_levels: true,
                additional_directories: true,
            }
        );

        let unprobed = HarnessCapabilities::for_acp(None);
        assert!(!unprobed.resume);
        assert!(!unprobed.native_system_prompt);
        assert!(!unprobed.permission_modes);
        assert!(!unprobed.model_selection);
        assert!(!unprobed.reasoning_levels);
        assert!(unprobed.interactive_approval);
        assert!(unprobed.additional_directories);
    }

    #[test]
    fn acp_derivation_only_uses_declared_capabilities() {
        // 宣告了 modes 但没有模型、思考配置项：只开权限模式这一项。
        let snapshot = AcpCapabilities {
            modes: vec![AcpMode {
                id: "default".to_string(),
                name: "Default".to_string(),
            }],
            ..AcpCapabilities::default()
        };
        let capabilities = HarnessCapabilities::for_acp(Some(&snapshot));
        assert!(capabilities.permission_modes);
        assert!(!capabilities.model_selection);
        assert!(!capabilities.reasoning_levels);
        assert!(!capabilities.resume);
        assert!(!capabilities.native_system_prompt);

        // 模型配置项存在但选择列表为空，仍视为可以按 id 选择模型。
        let snapshot = AcpCapabilities {
            config_options: vec![AcpConfigOption {
                id: "model".to_string(),
                name: "Model".to_string(),
                category: Some("model".to_string()),
                option_type: Some("select".to_string()),
                current_value: None,
                options: Vec::new(),
            }],
            ..AcpCapabilities::default()
        };
        assert!(HarnessCapabilities::for_acp(Some(&snapshot)).model_selection);
    }

    #[test]
    fn serializes_camel_case_fields() {
        let value = serde_json::to_value(HarnessCapabilities::default()).unwrap();
        let object = value.as_object().unwrap();
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "additionalDirectories",
                "interactiveApproval",
                "modelSelection",
                "nativeSystemPrompt",
                "permissionModes",
                "reasoningLevels",
                "resume",
            ]
        );
        assert!(object.values().all(|value| value == &serde_json::json!(false)));
    }

    #[test]
    fn legacy_snapshot_without_new_fields_defaults_to_false() {
        let legacy = serde_json::json!({
            "models": [],
            "currentModelId": null,
            "modes": [],
            "currentModeId": null,
            "configOptions": []
        });
        let snapshot: AcpCapabilities = serde_json::from_value(legacy).unwrap();
        assert!(!snapshot.load_session);
        assert!(!snapshot.native_system_prompt);
    }

    #[test]
    fn moder_harness_kind_round_trips_as_kebab_case() {
        let kind = HarnessKind::parse("moder").unwrap();
        assert_eq!(kind, HarnessKind::Moder);
        assert_eq!(kind.as_str(), "moder");
        assert_eq!(serde_json::to_string(&kind).unwrap(), "\"moder\"");
    }
}
