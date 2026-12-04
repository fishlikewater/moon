//! 房间领域类型与权限/回复模式枚举。

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

/// 房间类型：普通多人房间，或与单个智能体的直聊（隐藏房间）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RoomType {
    #[default]
    Group,
    Direct,
}

impl RoomType {
    pub const ALL: [Self; 2] = [Self::Group, Self::Direct];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Group => "group",
            Self::Direct => "direct",
        }
    }

    pub fn parse(value: &str) -> AppResult<Self> {
        match value {
            "group" => Ok(Self::Group),
            "direct" => Ok(Self::Direct),
            _ => Err(AppError::validation(format!(
                "roomType 必须是 {} 之一",
                Self::ALL.map(Self::as_str).join(" | ")
            ))),
        }
    }
}

/// 房间列表的归档过滤；默认只看活跃房间。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchivedFilter {
    Active,
    Archived,
    All,
}

impl ArchivedFilter {
    /// 查询参数 `archived`：缺省 active；`1`/`archived` 只看归档；`all` 全部。
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "0" | "active" => Some(Self::Active),
            "1" | "archived" => Some(Self::Archived),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

/// 房间默认回复模式：仅响应 @ 提及，或由内置主持人接管无 @ 消息。
/// 房间无 @ 时的响应模式：
/// - `all`：普通成员按 id 升序全部响应；
/// - `mentioned`：仅响应 @ 提及（默认）；
/// - `moderator`：交给内置主持人接管。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoomNoMentionMode {
    All,
    Mentioned,
    Moderator,
}

impl RoomNoMentionMode {
    pub const ALL: [Self; 3] = [Self::All, Self::Mentioned, Self::Moderator];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Mentioned => "mentioned",
            Self::Moderator => "moderator",
        }
    }

    pub fn parse(value: &str) -> AppResult<Self> {
        match value {
            "all" => Ok(Self::All),
            "mentioned" => Ok(Self::Mentioned),
            // 兼容 v42 之前的取值。
            "mentions" => Ok(Self::Mentioned),
            "moderator" => Ok(Self::Moderator),
            _ => Err(AppError::validation(format!(
                "noMentionMode 必须是 {} 之一",
                Self::ALL.map(Self::as_str).join(" | ")
            ))),
        }
    }
}

/// 新房间默认仅响应 @ 提及；旧房间由 v42 迁移从 reply_mode 映射。
pub const DEFAULT_ROOM_NO_MENTION_MODE: RoomNoMentionMode = RoomNoMentionMode::Mentioned;

/// 房间级 harness 权限模式。
///
/// - `plan`：计划模式，只读规划；
/// - `auto`：自主模式，可在工作区读写与执行，危险操作由 harness 拦截；
/// - `full`：完全访问，无审批、无沙箱。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoomPermissionMode {
    Plan,
    Auto,
    Full,
}

impl RoomPermissionMode {
    pub const ALL: [Self; 3] = [Self::Plan, Self::Auto, Self::Full];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Auto => "auto",
            Self::Full => "full",
        }
    }

    pub fn parse(value: &str) -> AppResult<Self> {
        match value {
            "plan" => Ok(Self::Plan),
            "auto" => Ok(Self::Auto),
            "full" => Ok(Self::Full),
            _ => Err(AppError::validation(format!(
                "permissionMode 必须是 {} 之一",
                Self::ALL.map(Self::as_str).join(" | ")
            ))),
        }
    }
}

/// 新房间默认自主模式；已有房间由 v10 迁移保持为 `full`。
pub const DEFAULT_ROOM_PERMISSION_MODE: RoomPermissionMode = RoomPermissionMode::Auto;

/// 房间讨论轮数上限的合法范围与默认值。
pub const MIN_ROOM_DISCUSSION_ROUNDS: i64 = 1;
pub const MAX_ROOM_DISCUSSION_ROUNDS: i64 = 50;
pub const DEFAULT_ROOM_DISCUSSION_ROUNDS: i64 = 5;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Room {
    pub id: i64,
    pub name: String,
    /// 主工作目录，也是 harness 的运行 cwd。
    pub workspace_dir: String,
    /// 房间绑定的全部目录；第一个与 `workspace_dir` 相同。
    pub workspace_dirs: Vec<String>,
    /// 主持人必须是房间成员；内置主持人方案下始终指向内置主持人。
    pub moderator_agent_id: Option<i64>,
    /// 房间成员 id，按 id 升序。
    pub member_ids: Vec<i64>,
    pub no_mention_mode: RoomNoMentionMode,
    pub discussion_max_rounds: i64,
    pub permission_mode: RoomPermissionMode,
    pub created_at: i64,
    /// 归档时间（epoch 毫秒）；None 表示活跃。归档只收起，不删除历史。
    pub archived_at: Option<i64>,
    /// 最近一条消息时间（epoch 毫秒）；无消息为 `None`，仅列表查询注入。
    pub last_activity_at: Option<i64>,
    /// 房间类型；直聊房间不进入普通房间列表与主持人回填。
    pub room_type: RoomType,
}

/// store 层创建参数。
#[derive(Debug, Clone)]
pub struct CreateRoomInput {
    pub name: String,
    pub workspace_dir: String,
    pub workspace_dirs: Vec<String>,
    pub moderator_agent_id: Option<i64>,
    pub member_ids: Vec<i64>,
    pub no_mention_mode: RoomNoMentionMode,
    pub discussion_max_rounds: i64,
    pub permission_mode: RoomPermissionMode,
    pub room_type: RoomType,
}

/// 局部更新：未传入的字段保持原值，`moderator_agent_id: Some(None)` 表示清空。
#[derive(Debug, Clone, Default)]
pub struct UpdateRoomInput {
    pub name: Option<String>,
    pub workspace_dir: Option<String>,
    pub workspace_dirs: Option<Vec<String>>,
    pub moderator_agent_id: Option<Option<i64>>,
    pub no_mention_mode: Option<RoomNoMentionMode>,
    pub discussion_max_rounds: Option<i64>,
    pub permission_mode: Option<RoomPermissionMode>,
}

/// 读位响应；`unreadCount` 由服务端按可见主线 agent 回复计算。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadState {
    pub last_read_seq: i64,
    pub last_read_message_id: i64,
    pub unread_count: i64,
}

/// 房间在侧栏的状态阶梯；由服务端按优先级判定，前端只渲染。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomStatus {
    NeedsYou,
    Failed,
    Running,
    Unread,
    Idle,
}

/// 房间概览：完整房间对象 + 服务端状态与交互计数。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomOverview {
    pub room: Room,
    pub status: RoomStatus,
    pub unread_count: i64,
    pub pending_interaction_count: i64,
    pub orphaned_interaction_count: i64,
    pub last_read_seq: i64,
}
