//! 收件箱：跨房间待办的派生结果与分区。
//!
//! 收件箱不单独存源数据；`inbox_state` 只记录 done/snoozed 覆盖。字段与
//! `shared/src/index.ts`、`web/src/api/client.ts` 的 camelCase 契约一致。

use serde::{Deserialize, Serialize};

/// 为什么出现在收件箱。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxReason {
    /// 待审批。
    Approval,
    /// 待回答。
    Question,
    /// 运行失败。
    Failed,
    /// 运行进行中。
    Running,
    /// 完成未读。
    Unread,
    /// 任务等待验收。
    Review,
    CollaborationReview,
    /// 任务被阻塞。
    Blocked,
    /// 来源候选等待接受或忽略。
    Candidate,
}

/// 「现在该谁动」的四个分区。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxSection {
    NeedsYou,
    Running,
    Snoozed,
    Done,
}

/// 一条收件箱项；`key` 是动作接口的路径参数。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxItem {
    pub key: String,
    pub room_id: i64,
    pub room_name: String,
    pub agent_id: Option<i64>,
    pub agent_name: Option<String>,
    pub reason: InboxReason,
    pub section: InboxSection,
    pub created_at: i64,
    pub unread_count: i64,
    pub interaction_id: Option<i64>,
    pub interaction_status: Option<String>,
    pub run_id: Option<i64>,
    /// 任务注意力项关联的任务。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<i64>,
    /// 工作流注意力项关联的运行。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_run_id: Option<i64>,
    /// 来源候选关联的候选 id。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate_id: Option<i64>,
    /// 候选标题；仅来源候选携带。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// 候选摘要；仅来源候选携带。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub snoozed_until: Option<i64>,
}

/// 四分区计数；侧栏只取 `needsYou`。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxCounts {
    pub needs_you: i64,
    pub running: i64,
    pub snoozed: i64,
    pub done: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxResponse {
    pub items: Vec<InboxItem>,
    pub counts: InboxCounts,
}

/// 稍后处理的可选时长；v1 只提供三档，不支持自定义日期。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnoozeUntil {
    OneHour,
    Tomorrow,
    NextWeek,
}

impl SnoozeUntil {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "1h" => Some(Self::OneHour),
            "tomorrow" => Some(Self::Tomorrow),
            "next_week" => Some(Self::NextWeek),
            _ => None,
        }
    }

    /// 从当前时刻起算的到期时间（epoch 毫秒）。
    pub fn deadline(self, now: i64) -> i64 {
        let delta = match self {
            Self::OneHour => 3_600_000,
            Self::Tomorrow => 86_400_000,
            Self::NextWeek => 604_800_000,
        };
        now.saturating_add(delta)
    }
}
