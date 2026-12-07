//! 首次使用引导的完成度快照。

use serde::{Deserialize, Serialize};

/// 四步引导的完成度；全部来自数据库事实，客户端不再推断。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingStatus {
    /// 已保存的模型供应商数量。
    pub providers: i64,
    /// 非内置智能体数量；内置主持人不计入引导完成度。
    pub agents: i64,
    /// 活跃群房间数量；直聊与归档房间不计入。
    pub rooms: i64,
    /// 活跃群房间内的用户消息数量；直聊消息不计入。
    pub user_messages: i64,
    /// 第一个活跃群房间 id；用于「发第一条消息」的直达入口。
    pub first_room_id: Option<i64>,
}
