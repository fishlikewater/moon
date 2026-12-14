//! harness 运行事件与输入。

use std::time::Duration;

use serde_json::Value;

use crate::domain::agent::ModelConfig;
use crate::domain::interaction::{InteractionDecision, InteractionRequest};
use crate::domain::room::RoomPermissionMode;
use crate::domain::session::RunSessionContext;

/// harness 运行事件流。
///
/// - `TextDelta`：增量文本，调用方按到达顺序追加；
/// - `Reasoning`：模型思考片段，只能进入运行活动流；
/// - `ToolStart` / `ToolEnd`：工具调用开始与结束；
/// - `Usage`：本轮 token、工具次数与耗时；
/// - `Status`：阶段提示；
/// - `Session`：适配器解析到实际 harness 会话 ID，每个运行至多一次；
/// - `InteractionRequested`：需要用户决定权限（或回答提问）；
/// - `InteractionResolved`：交互已由用户或自动策略处理；
/// - `Final`：最终完整文本；
/// - `Error`：失败摘要。
#[derive(Debug, Clone)]
pub enum RunEvent {
    TextDelta(String),
    Reasoning(String),
    ToolStart {
        tool_call_id: String,
        name: String,
        input: Value,
    },
    ToolEnd {
        tool_call_id: Option<String>,
        name: Option<String>,
        ok: bool,
        detail: String,
    },
    Usage {
        token_count: Option<i64>,
        context_size: Option<i64>,
        tool_call_count: Option<i64>,
        duration_ms: Option<i64>,
    },
    Status(String),
    Session(String),
    InteractionRequested {
        request: InteractionRequest,
    },
    InteractionResolved {
        interaction_id: String,
        decision: InteractionDecision,
    },
    Final(String),
    Error(String),
}

/// 执行器运行注入给 harness 的 Moon 控制面环境。
///
/// 适配器只在 spawn 时把这些值变成环境变量；提示词与 CLI 都依赖它们
/// 定位本机端点，不把令牌写入任何参数或日志。
#[derive(Debug, Clone)]
pub struct MoonRunContext {
    pub run_id: i64,
    pub room_id: i64,
    pub task_id: Option<i64>,
    /// 当前可执行文件路径（`moon`/`moon-server`）。
    pub cli_path: String,
    pub data_dir: String,
    pub api_base: String,
}

impl MoonRunContext {
    /// 适配器 spawn 前追加的环境变量。
    pub fn env_pairs(&self) -> Vec<(&'static str, String)> {
        let mut pairs = vec![
            ("MOON_RUN_ID", self.run_id.to_string()),
            ("MOON_ROOM_ID", self.room_id.to_string()),
            ("MOON_CLI", self.cli_path.clone()),
            ("MOON_DATA_DIR", self.data_dir.clone()),
            ("MOON_API_BASE", self.api_base.clone()),
        ];
        if let Some(task_id) = self.task_id {
            pairs.push(("MOON_TASK_ID", task_id.to_string()));
        }
        pairs
    }
}

/// 一次 harness 运行的最小输入；适配器只做 I/O 转换。
#[derive(Debug, Clone)]
pub struct RunInput {
    pub prompt: String,
    pub workspace_dir: String,
    /// 主目录之外的附加工作目录；不支持多目录的适配器可以忽略。
    pub additional_directories: Vec<String>,
    pub config: Option<ModelConfig>,
    /// 会话上下文；None 表示本次运行独立，不保留会话。
    pub session: Option<RunSessionContext>,
    /// 系统级身份与人设；支持原生 system prompt 的适配器优先使用。
    pub system_prompt: Option<String>,
    /// 当前 harness 会话是否已经持有该 system prompt；不支持原生通道的
    /// 适配器只在此值为 false 时把它并入 prompt，避免复用会话重复。
    pub system_prompt_delivered: bool,
    /// 房间级权限模式；None 时沿用适配器原有默认。
    pub permission_mode: Option<RoomPermissionMode>,
    /// 本次运行的总时长上限；None 表示不限制。
    pub timeout: Option<Duration>,
    /// Moon 控制面环境；普通运行与无控制面的场景为 None。
    pub moon: Option<MoonRunContext>,
}
