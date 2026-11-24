//! 远程访问设备与权限级别。
//!
//! 设备只能通过一次性配对码加入；令牌明文只在配对响应中出现一次，
//! 数据层只保存其 SHA-256 哈希。权限级别由创建配对码的主机选择。

use serde::{Deserialize, Serialize};

/// 远程设备的访问级别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteScope {
    /// 只读：仅允许 GET/HEAD/OPTIONS 与申请 WebSocket 票据。
    ReadOnly,
    /// 可操作：可发消息、操作任务，但不能改设置或把房间切到 full。
    Operable,
    /// 完全访问：不受设备级限制。
    Full,
}

impl RemoteScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Operable => "operable",
            Self::Full => "full",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "read_only" => Some(Self::ReadOnly),
            "operable" => Some(Self::Operable),
            "full" => Some(Self::Full),
            _ => None,
        }
    }

    /// 只读设备不参与任何写操作。
    pub fn allows_write(self) -> bool {
        !matches!(self, Self::ReadOnly)
    }

    /// 敏感操作（改设置、房间切 full）只向完全访问开放。
    pub fn is_full(self) -> bool {
        matches!(self, Self::Full)
    }
}

/// 已配对设备；`token_hash` 从不出现在 API 响应里。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDevice {
    pub id: i64,
    pub name: String,
    pub scope: RemoteScope,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked_at: Option<i64>,
}
