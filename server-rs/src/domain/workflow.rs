//! 脚本化工作流的定义、运行与命名步骤。
//!
//! 运行状态机：`running → completed | stopped | failed | paused | cancelled`。
//! 进程重启把 `running` 改为 `paused`，由显式 resume 继续。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 从数据目录发现的脚本定义。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinition {
    pub name: String,
    pub version: i64,
    /// 相对 `workflows/` 的文件名。
    pub file: String,
    pub script_hash: String,
    pub valid: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowRunStatus {
    Running,
    Paused,
    Completed,
    Stopped,
    Failed,
    Cancelled,
}

impl WorkflowRunStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "running" => Some(Self::Running),
            "paused" => Some(Self::Paused),
            "completed" => Some(Self::Completed),
            "stopped" => Some(Self::Stopped),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    /// 终态不再接受 resume，也不能被重放改写。
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Stopped | Self::Failed | Self::Cancelled
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowStepKind {
    Step,
    Agent,
    Ask,
    Wait,
}

impl WorkflowStepKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Step => "step",
            Self::Agent => "agent",
            Self::Ask => "ask",
            Self::Wait => "wait",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "step" => Some(Self::Step),
            "agent" => Some(Self::Agent),
            "ask" => Some(Self::Ask),
            "wait" => Some(Self::Wait),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowStepStatus {
    Running,
    Waiting,
    Done,
    Failed,
}

impl WorkflowStepStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "running" => Some(Self::Running),
            "waiting" => Some(Self::Waiting),
            "done" => Some(Self::Done),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRun {
    pub id: i64,
    pub name: String,
    pub version: i64,
    pub script_hash: String,
    pub room_id: i64,
    pub status: WorkflowRunStatus,
    pub title: Option<String>,
    pub payload: Value,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub ended_at: Option<i64>,
    /// 由工作流触发器启动时关联的触发器 id。
    pub trigger_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStep {
    pub id: i64,
    pub run_id: i64,
    pub name: String,
    pub kind: WorkflowStepKind,
    pub status: WorkflowStepStatus,
    /// `ask` 的问题/选项或 `agent` 的 brief；等待界面据此渲染。
    pub input: Option<Value>,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunDetail {
    pub run: WorkflowRun,
    pub steps: Vec<WorkflowStep>,
}

/// 新建运行所需字段。
pub struct NewWorkflowRun<'a> {
    pub name: &'a str,
    pub version: i64,
    pub script_hash: &'a str,
    pub room_id: i64,
    pub payload: &'a Value,
    /// 触发器启动时写入；手工启动为 None。
    pub trigger_id: Option<i64>,
}

/// 工作流触发器元数据；不包含 token 或哈希。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrigger {
    pub id: i64,
    pub workflow_name: String,
    /// 创建时固定的版本；脚本升级不改变既有触发器。
    pub version: i64,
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
pub struct WorkflowTriggerCreated {
    pub trigger: WorkflowTrigger,
    pub token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_secret: Option<String>,
}

/// 外部触发结果；`duplicate` 为真时返回原运行且不重复启动。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTriggerResult {
    pub run: WorkflowRun,
    pub duplicate: bool,
}
