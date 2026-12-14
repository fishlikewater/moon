//! 运行、运行活动与运行详情领域类型。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::message::Message;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    Running,
    Succeeded,
    Failed,
    Interrupted,
}

impl RunStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "running" => Some(Self::Running),
            "succeeded" => Some(Self::Succeeded),
            "failed" => Some(Self::Failed),
            "interrupted" => Some(Self::Interrupted),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunReportState {
    Progress,
    Waiting,
    Ready,
    Blocked,
    Failed,
    Dropped,
}

impl RunReportState {
    pub const ALL: [Self; 6] = [
        Self::Progress,
        Self::Waiting,
        Self::Ready,
        Self::Blocked,
        Self::Failed,
        Self::Dropped,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Progress => "progress",
            Self::Waiting => "waiting",
            Self::Ready => "ready",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
            Self::Dropped => "dropped",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "progress" => Some(Self::Progress),
            "waiting" => Some(Self::Waiting),
            "ready" => Some(Self::Ready),
            "blocked" => Some(Self::Blocked),
            "failed" => Some(Self::Failed),
            "dropped" => Some(Self::Dropped),
            _ => None,
        }
    }
}

/// 执行器在一次运行中提交的结构化汇报；只追加，不覆盖历史。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReport {
    pub id: i64,
    pub run_id: i64,
    pub task_id: Option<i64>,
    pub state: RunReportState,
    pub summary: String,
    pub detail: Option<serde_json::Value>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunFailureKind {
    /// 凭据无效、无权限。
    Auth,
    /// 额度或余额不足。
    Quota,
    /// 触发限流。
    RateLimit,
    /// 连接失败、DNS、连接被重置。
    Network,
    /// 运行总时长超时。
    Timeout,
    /// 上游服务 5xx 或不可用。
    Provider,
    /// 配置缺失：供应商停用、harness 未绑定、模型不可用。
    Config,
    /// harness 进程启动、读写或协议失败。
    Harness,
    /// 输出为空或无法解析。
    Output,
    /// 进程重启导致运行中断。
    Interrupted,
    /// 无法归类的错误。
    Unknown,
}

impl RunFailureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auth => "auth",
            Self::Quota => "quota",
            Self::RateLimit => "rate_limit",
            Self::Network => "network",
            Self::Timeout => "timeout",
            Self::Provider => "provider",
            Self::Config => "config",
            Self::Harness => "harness",
            Self::Output => "output",
            Self::Interrupted => "interrupted",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "auth" => Some(Self::Auth),
            "quota" => Some(Self::Quota),
            "rate_limit" => Some(Self::RateLimit),
            "network" => Some(Self::Network),
            "timeout" => Some(Self::Timeout),
            "provider" => Some(Self::Provider),
            "config" => Some(Self::Config),
            "harness" => Some(Self::Harness),
            "output" => Some(Self::Output),
            "interrupted" => Some(Self::Interrupted),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelAttempt {
    /// 本次尝试使用的模型 id；未配置模型时为 None。
    pub model: Option<String>,
    /// 本次尝试的失败分类；成功尝试为 None。
    pub failure_kind: Option<RunFailureKind>,
    /// 失败摘要；成功尝试为 None。
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRun {
    pub id: i64,
    pub room_id: i64,
    pub agent_id: i64,
    pub task_id: Option<i64>,
    pub status: RunStatus,
    pub prompt: String,
    pub result: Option<String>,
    pub error: Option<String>,
    /// 失败分类；成功运行与旧数据为 None。
    pub failure_kind: Option<RunFailureKind>,
    /// harness 上报的累计 token 数；未知时为 None。
    pub token_count: Option<i64>,
    /// harness 的上下文窗口/已用大小；仅 ACP 上报。
    pub context_size: Option<i64>,
    /// 本次运行最终生效的模型 id；换路后为候选模型，旧运行或未配置模型为空。
    pub model_id: Option<String>,
    /// 最终生效模型的每百万 token 单价（美元 micros）；未知为空。
    pub model_price_micros: Option<i64>,
    /// 本次运行的模型尝试链；旧数据为空数组。
    pub model_attempts: Vec<ModelAttempt>,
    pub harness_session_id: Option<String>,
    pub created_at: i64,
    pub finished_at: Option<i64>,
    /// 运行前工作区快照（隐藏 ref 的 commit SHA）；非 Git 或失败时为空。
    pub checkpoint_before: Option<String>,
    /// 运行后工作区快照；用于计算本次运行的改动。
    pub checkpoint_after: Option<String>,
    /// 检查点所属工作区（任务 worktree 或房间/智能体工作区）；旧数据为空。
    pub checkpoint_workspace: Option<String>,
    /// 本次运行是否以 `NO_REPLY` 静默结束；仅进程内使用，不序列化、不落库。
    #[serde(skip)]
    pub silent: bool,
}

/// 单个文件在运行前后的改动；行数统计对二进制文件为空。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunChangeFile {
    /// 仓库相对路径（使用 `/` 分隔）。
    pub path: String,
    /// `A` 新增、`M` 修改、`D` 删除。
    pub status: String,
    pub insertions: Option<i64>,
    pub deletions: Option<i64>,
    pub binary: bool,
    /// 当前工作区中的字节数；文件已删除或不可读时为 None。
    pub size: Option<u64>,
}

/// 运行改动查询结果；不可用时 `reason` 说明原因。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunChanges {
    /// `available` 或 `unavailable`。
    pub availability: String,
    pub reason: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
    pub files: Vec<RunChangeFile>,
}

impl RunChanges {
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            availability: "unavailable".to_string(),
            reason: Some(reason.into()),
            before: None,
            after: None,
            files: Vec::new(),
        }
    }
}

/// 发送前的上下文估算；`estimated_tokens` 固定为字符数除以 4 向上取整。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextPreview {
    pub enabled: bool,
    pub budget_chars: i64,
    pub raw_chars: usize,
    pub effective_chars: usize,
    pub estimated_tokens: usize,
    pub included_messages: usize,
    pub compressed_messages: usize,
    pub omitted_messages: usize,
    pub session_reused: bool,
}

/// 运行活动类型：推理、工具调用、用量、审批与阶段状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunActivityKind {
    Reasoning,
    Tool,
    Usage,
    Approval,
    Status,
}

impl RunActivityKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reasoning => "reasoning",
            Self::Tool => "tool",
            Self::Usage => "usage",
            Self::Approval => "approval",
            Self::Status => "status",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "reasoning" => Some(Self::Reasoning),
            "tool" => Some(Self::Tool),
            "usage" => Some(Self::Usage),
            "approval" => Some(Self::Approval),
            "status" => Some(Self::Status),
            _ => None,
        }
    }
}

/// 活动登记时的结构化元数据；当前只有工具活动使用，其余活动保持默认空值。
#[derive(Debug, Clone, Default)]
pub struct RunActivityMeta {
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    pub input: Option<Value>,
    pub ok: Option<bool>,
}

/// 一次 harness 运行期间的一条可展示活动；运行期间广播前落库，重启后仍可回看。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunActivity {
    pub run_id: i64,
    pub seq: i64,
    pub kind: RunActivityKind,
    pub title: String,
    pub detail: Option<String>,
    /// 工具调用 id；前端按它配对同一调用的 start/end 活动。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// 工具名；结构化保存，避免前端从标题解析。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// 工具输入的 JSON 文本；超长时服务端存为截断后的 JSON 字符串。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// 工具调用结果；运行中的 start 活动缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunDetailResponse {
    pub run: AgentRun,
    pub activities: Vec<RunActivity>,
    pub messages: Vec<Message>,
}
