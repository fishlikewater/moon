//! 外部来源：来源配置、触发记录与收件箱候选。
//!
//! 配置里的令牌只允许在创建/更新请求中出现；序列化时统一掩码为 `***`，
//! 服务内部读取原始字段用于轮询，API 响应不会回显秘密。

use serde::{Serialize, Serializer};
use serde_json::Value;

/// 来源的处理模式：关闭、仅观察（生成候选）、自动建任务。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SourceMode {
    Off,
    #[default]
    Observe,
    Auto,
}

impl SourceMode {
    pub const ALL: [Self; 3] = [Self::Off, Self::Observe, Self::Auto];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Observe => "observe",
            Self::Auto => "auto",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" => Some(Self::Off),
            "observe" => Some(Self::Observe),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
}

/// 触发最终去向；`ignored` 保留审计但不打扰人。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerDisposition {
    Ignored,
    Candidate,
    Accepted,
}

impl TriggerDisposition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ignored => "ignored",
            Self::Candidate => "candidate",
            Self::Accepted => "accepted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ignored" => Some(Self::Ignored),
            "candidate" => Some(Self::Candidate),
            "accepted" => Some(Self::Accepted),
            _ => None,
        }
    }
}

/// 候选状态：待处理、已接受（已建任务）、已忽略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateStatus {
    Pending,
    Accepted,
    Ignored,
}

impl CandidateStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Ignored => "ignored",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "accepted" => Some(Self::Accepted),
            "ignored" => Some(Self::Ignored),
            _ => None,
        }
    }
}

/// 序列化时把配置里的令牌替换为掩码；其余字段保持原样。
fn mask_config<S>(config: &Value, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let mut masked = config.clone();
    if let Some(object) = masked.as_object_mut() {
        if object.contains_key("token") {
            object.insert("token".to_string(), Value::String("***".to_string()));
        }
    }
    masked.serialize(serializer)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub id: i64,
    pub room_id: i64,
    pub kind: String,
    pub name: String,
    /// 原始配置；序列化时令牌掩码为 `***`。
    #[serde(serialize_with = "mask_config")]
    pub config: Value,
    pub mode: SourceMode,
    pub rules_text: String,
    pub state: Value,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceTrigger {
    pub id: i64,
    pub source_id: i64,
    pub external_id: String,
    pub kind: String,
    pub actor: String,
    pub title: String,
    pub body: String,
    pub url: String,
    pub disposition: TriggerDisposition,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntakeCandidate {
    pub id: i64,
    pub source_id: i64,
    /// 冗余的来源名称，便于收件箱与候选列表直接展示。
    pub source_name: String,
    pub trigger_id: i64,
    pub room_id: i64,
    pub status: CandidateStatus,
    pub task_id: Option<i64>,
    pub title: String,
    pub summary: String,
    pub created_at: i64,
    pub decided_at: Option<i64>,
}
