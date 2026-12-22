//! 运行期间的人工交互（权限审批与提问）模型。
//!
//! 适配器只负责把 harness 的协议请求转成 [`InteractionRequest`]，并在用户
//! 决策后按各自协议回写；展示、广播与持久化由服务层负责。

use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};

use crate::domain::room::RoomPermissionMode;
use crate::error::AppResult;

/// 交互类型；一期只处理权限审批，提问保留模型供后续接入。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InteractionKind {
    Permission,
    Question,
}

impl InteractionKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Question => "question",
        }
    }
}

/// 前端展示的一个可选项；`id` 会原样回传给适配器。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionOption {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    /// 适配器原生类别（如 `allow_once` / `reject_once` / `allow`）。
    pub kind: String,
}

/// 一次待处理的人工交互。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionRequest {
    pub id: String,
    pub kind: InteractionKind,
    pub title: String,
    pub detail: Option<String>,
    pub options: Vec<InteractionOption>,
    /// 过期时间（epoch 毫秒）；到点后服务层按取消处理。
    pub expires_at: i64,
}

/// 用户或自动策略给出的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum InteractionDecision {
    Selected {
        #[serde(rename = "optionId")]
        option_id: String,
    },
    /// 自由文本回答；用于 `kind=question` 且未提供选项的提问。
    Answered { text: String },
    Cancelled,
    Declined,
}

impl InteractionDecision {
    pub fn selected(option_id: impl Into<String>) -> Self {
        Self::Selected {
            option_id: option_id.into(),
        }
    }
}

/// 交互的持久化状态；只允许从 `pending` 迁出，终态互斥。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InteractionStatus {
    Pending,
    Resolved,
    Cancelled,
    Expired,
    Orphaned,
    Abandoned,
}

impl InteractionStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Resolved => "resolved",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
            Self::Orphaned => "orphaned",
            Self::Abandoned => "abandoned",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "resolved" => Some(Self::Resolved),
            "cancelled" => Some(Self::Cancelled),
            "expired" => Some(Self::Expired),
            "orphaned" => Some(Self::Orphaned),
            "abandoned" => Some(Self::Abandoned),
            _ => None,
        }
    }
}

/// 一次交互的持久化记录；`request` 保留原始 wire 结构，供客户端卡片直接渲染。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionRecord {
    /// 数据库行 id；retry/abandon 路径参数使用它。
    pub id: i64,
    pub run_id: i64,
    pub request: InteractionRequest,
    pub status: InteractionStatus,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
    /// 终态决策；外部提问（`moon ask`）用它回传答案。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<InteractionDecision>,
}

/// 适配器等待交互结果时使用的 future；拆成别名便于在 trait 中返回。
pub type InteractionFuture<'a> =
    Pin<Box<dyn Future<Output = AppResult<InteractionDecision>> + Send + 'a>>;

/// 交互通道：适配器在需要人工决策时调用，服务层负责展示与等待。
pub trait InteractionBroker: Send + Sync {
    fn request(&self, request: InteractionRequest) -> InteractionFuture<'_>;

    /// 运行期间最新的房间权限模式；支持房间权限动态切换的 broker 返回 `Some`。
    fn current_permission_mode(&self) -> Option<RoomPermissionMode> {
        None
    }
}

/// 默认等待时长（秒）：无人应答按取消处理。
pub const DEFAULT_INTERACTION_TIMEOUT_SECS: u64 = 300;

/// 从当前时刻起算的默认过期时间（epoch 毫秒）。
pub fn default_expires_at() -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    now.as_millis() as i64 + DEFAULT_INTERACTION_TIMEOUT_SECS as i64 * 1000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_for_wire_contract() {
        let request = InteractionRequest {
            id: "i-1".to_string(),
            kind: InteractionKind::Permission,
            title: "写入文件".to_string(),
            detail: Some("需要写入 report.md".to_string()),
            options: vec![InteractionOption {
                id: "allow-1".to_string(),
                label: "允许一次".to_string(),
                description: None,
                kind: "allow_once".to_string(),
            }],
            expires_at: 1_700_000_000_000,
        };
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(value["kind"], "permission");
        assert_eq!(value["expiresAt"], 1_700_000_000_000_i64);
        assert_eq!(value["options"][0]["id"], "allow-1");

        let selected = serde_json::to_value(InteractionDecision::selected("allow-1")).unwrap();
        assert_eq!(selected, serde_json::json!({ "type": "selected", "optionId": "allow-1" }));
        assert_eq!(
            serde_json::to_value(InteractionDecision::Answered {
                text: "继续".to_string()
            })
            .unwrap(),
            serde_json::json!({ "type": "answered", "text": "继续" })
        );
        assert_eq!(
            serde_json::to_value(InteractionDecision::Cancelled).unwrap(),
            serde_json::json!({ "type": "cancelled" })
        );
    }
}
