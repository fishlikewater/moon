//! 房间「建议下一提示」领域类型。
//!
//! 建议只存在服务端内存：进程重启即失效，也不进入消息历史。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSuggestion {
    pub room_id: i64,
    /// 触发本次建议的运行 id；前端据此判断建议是否已过期。
    pub run_id: i64,
    pub text: String,
    /// epoch 毫秒。
    pub created_at: i64,
}
