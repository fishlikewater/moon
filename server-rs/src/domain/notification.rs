//! 通知：从运行结束与待处理交互派生的只读提醒。

use serde::Serialize;

/// 通知类型；前端按类型开关过滤。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    RunFinished,
    RunFailed,
    NeedsYou,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationItem {
    /// 稳定事件键，前端用于去重。
    pub key: String,
    pub kind: NotificationKind,
    pub room_id: i64,
    pub room_name: String,
    pub agent_id: i64,
    pub agent_name: String,
    /// epoch 毫秒：运行结束时间或交互创建时间。
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationList {
    pub items: Vec<NotificationItem>,
    /// 本次结果的最新时间；没有项时回显 `since`。
    pub latest_at: i64,
}
