//! Webhook 凭据与触发结果。

use serde::Serialize;

use crate::domain::task::Task;

/// 房间 webhook 元数据；不包含 token 或哈希。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomWebhook {
    pub id: i64,
    pub room_id: i64,
    pub name: String,
    pub created_at: i64,
    pub last_triggered_at: Option<i64>,
    /// 终态回调地址；未配置为 None。签名密钥不回显。
    pub callback_url: Option<String>,
}

/// 创建结果：明文 token 与回调签名密钥只在此响应出现一次。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookCreated {
    pub webhook: RoomWebhook,
    pub token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_secret: Option<String>,
}

/// 触发结果；`duplicate` 为真时返回原任务且不重复启动。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookTriggerResult {
    pub task: Task,
    pub duplicate: bool,
}
