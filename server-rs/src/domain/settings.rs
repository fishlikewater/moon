//! 应用级设置：服务端持久化的默认值与可调上限。
//!
//! 只保存跨页面共享的默认值；主题、侧栏折叠等纯浏览器偏好仍由前端
//! localStorage 管理，不进入这里。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::room::RoomPermissionMode;
use crate::error::{AppError, AppResult};

/// 新建房间默认权限模式。
pub const DEFAULT_ROOM_PERMISSION_MODE: RoomPermissionMode = RoomPermissionMode::Auto;
/// 新建房间默认讨论轮数。
pub const DEFAULT_ROOM_DISCUSSION_ROUNDS: i64 = 5;
/// 上下文压缩默认开启。
pub const DEFAULT_CONTEXT_COMPRESSION_ENABLED: bool = true;
/// 上下文提示词默认字符预算。
pub const DEFAULT_CONTEXT_BUDGET_CHARS: i64 = 24_000;
/// 单附件默认上限：25 MiB。
pub const DEFAULT_ATTACHMENT_MAX_FILE_BYTES: i64 = 26_214_400;
/// 单条消息默认附件数量上限。
pub const DEFAULT_ATTACHMENT_MAX_FILES_PER_MESSAGE: i64 = 10;
/// 进程重启后默认自动续跑被中断的编排任务。
pub const DEFAULT_AUTO_RESUME_TASKS: bool = true;
/// 远程访问默认关闭；只有用户显式开启才监听局域网。
pub const DEFAULT_REMOTE_ACCESS_ENABLED: bool = false;
/// 远程 TLS 监听默认端口。
pub const DEFAULT_REMOTE_ACCESS_PORT: i64 = 8443;
/// 「建议下一提示」默认关闭。
pub const DEFAULT_SUGGEST_NEXT_PROMPT_ENABLED: bool = false;
/// 通知默认开启：运行成功结束、失败、待处理交互与桌面系统通知。
pub const DEFAULT_NOTIFY_RUN_FINISHED: bool = true;
pub const DEFAULT_NOTIFY_RUN_FAILED: bool = true;
pub const DEFAULT_NOTIFY_NEEDS_YOU: bool = true;
pub const DEFAULT_NOTIFY_DESKTOP_ENABLED: bool = true;
/// 建议模型 id 最大长度。
pub const MAX_SUGGESTION_MODEL_ID_CHARS: usize = 128;
/// 远程端口下界：避免占用系统保留端口。
pub const MIN_REMOTE_ACCESS_PORT: i64 = 1024;
pub const MAX_REMOTE_ACCESS_PORT: i64 = 65_535;

pub const MIN_ROOM_DISCUSSION_ROUNDS: i64 = 1;
pub const MAX_ROOM_DISCUSSION_ROUNDS: i64 = 50;
pub const MIN_CONTEXT_BUDGET_CHARS: i64 = 2_000;
pub const MAX_CONTEXT_BUDGET_CHARS: i64 = 1_000_000;
pub const MIN_ATTACHMENT_MAX_FILE_BYTES: i64 = 1_048_576;
pub const MAX_ATTACHMENT_MAX_FILE_BYTES: i64 = 104_857_600;
pub const MIN_ATTACHMENT_MAX_FILES_PER_MESSAGE: i64 = 1;
pub const MAX_ATTACHMENT_MAX_FILES_PER_MESSAGE: i64 = 20;
/// 运行总时长上限：`0` 表示不限制，其余取值范围为秒。
pub const MIN_RUN_TIMEOUT_SECS: i64 = 60;
pub const MAX_RUN_TIMEOUT_SECS: i64 = 86_400;

pub const SETTINGS_KEYS: [&str; 19] = [
    "defaultRoomPermissionMode",
    "defaultRoomDiscussionRounds",
    "contextCompressionEnabled",
    "contextBudgetChars",
    "attachmentMaxFileBytes",
    "attachmentMaxFilesPerMessage",
    "runTimeoutSecs",
    "zcodeBinPath",
    "codexBinPath",
    "remoteAccessEnabled",
    "remoteAccessPort",
    "suggestNextPromptEnabled",
    "suggestNextPromptProviderId",
    "suggestNextPromptModelId",
    "notifyRunFinished",
    "notifyRunFailed",
    "notifyNeedsYou",
    "notifyDesktopEnabled",
    "autoResumeTasks",
];

/// harness 可执行文件覆盖路径的最大长度。
pub const MAX_BIN_PATH_CHARS: usize = 1024;

/// 应用设置全集；JSON 与前端契约均为 camelCase。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub default_room_permission_mode: RoomPermissionMode,
    pub default_room_discussion_rounds: i64,
    pub context_compression_enabled: bool,
    pub context_budget_chars: i64,
    pub attachment_max_file_bytes: i64,
    pub attachment_max_files_per_message: i64,
    /// 运行总时长上限（秒）；`0` 表示不限制。
    pub run_timeout_secs: i64,
    /// zcode 可执行文件覆盖；空字符串表示自动检测。
    pub zcode_bin_path: String,
    /// codex 可执行文件覆盖；空字符串表示自动检测。
    pub codex_bin_path: String,
    /// 是否监听局域网远程访问；默认关闭。
    pub remote_access_enabled: bool,
    /// 远程 TLS 监听端口。
    pub remote_access_port: i64,
    /// 是否在成功聊天后生成「建议下一提示」；默认关闭。
    pub suggest_next_prompt_enabled: bool,
    /// 生成建议使用的供应商 id；`0` 表示未选择。
    pub suggest_next_prompt_provider_id: i64,
    /// 生成建议使用的模型 id；空串表示未选择。
    pub suggest_next_prompt_model_id: String,
    /// 运行成功结束是否提示。
    pub notify_run_finished: bool,
    /// 运行失败是否提示。
    pub notify_run_failed: bool,
    /// 待处理交互是否提示。
    pub notify_needs_you: bool,
    /// 是否同时发送桌面系统通知。
    pub notify_desktop_enabled: bool,
    /// 服务重启后是否自动续跑被中断的编排任务。
    pub auto_resume_tasks: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            default_room_permission_mode: DEFAULT_ROOM_PERMISSION_MODE,
            default_room_discussion_rounds: DEFAULT_ROOM_DISCUSSION_ROUNDS,
            context_compression_enabled: DEFAULT_CONTEXT_COMPRESSION_ENABLED,
            context_budget_chars: DEFAULT_CONTEXT_BUDGET_CHARS,
            attachment_max_file_bytes: DEFAULT_ATTACHMENT_MAX_FILE_BYTES,
            attachment_max_files_per_message: DEFAULT_ATTACHMENT_MAX_FILES_PER_MESSAGE,
            run_timeout_secs: crate::adapters::DEFAULT_RUN_TIMEOUT_SECS as i64,
            zcode_bin_path: String::new(),
            codex_bin_path: String::new(),
            remote_access_enabled: DEFAULT_REMOTE_ACCESS_ENABLED,
            remote_access_port: DEFAULT_REMOTE_ACCESS_PORT,
            suggest_next_prompt_enabled: DEFAULT_SUGGEST_NEXT_PROMPT_ENABLED,
            suggest_next_prompt_provider_id: 0,
            suggest_next_prompt_model_id: String::new(),
            notify_run_finished: DEFAULT_NOTIFY_RUN_FINISHED,
            notify_run_failed: DEFAULT_NOTIFY_RUN_FAILED,
            notify_needs_you: DEFAULT_NOTIFY_NEEDS_YOU,
            notify_desktop_enabled: DEFAULT_NOTIFY_DESKTOP_ENABLED,
            auto_resume_tasks: DEFAULT_AUTO_RESUME_TASKS,
        }
    }
}

impl AppSettings {
    /// 存储用的键值对；布尔用 `1`/`0`，数字用十进制字符串。
    pub fn to_pairs(&self) -> Vec<(&'static str, String)> {
        vec![
            (
                "defaultRoomPermissionMode",
                self.default_room_permission_mode.as_str().to_string(),
            ),
            (
                "defaultRoomDiscussionRounds",
                self.default_room_discussion_rounds.to_string(),
            ),
            (
                "contextCompressionEnabled",
                if self.context_compression_enabled {
                    "1".to_string()
                } else {
                    "0".to_string()
                },
            ),
            ("contextBudgetChars", self.context_budget_chars.to_string()),
            (
                "attachmentMaxFileBytes",
                self.attachment_max_file_bytes.to_string(),
            ),
            (
                "attachmentMaxFilesPerMessage",
                self.attachment_max_files_per_message.to_string(),
            ),
            ("runTimeoutSecs", self.run_timeout_secs.to_string()),
            ("zcodeBinPath", self.zcode_bin_path.clone()),
            ("codexBinPath", self.codex_bin_path.clone()),
            (
                "remoteAccessEnabled",
                if self.remote_access_enabled {
                    "1".to_string()
                } else {
                    "0".to_string()
                },
            ),
            ("remoteAccessPort", self.remote_access_port.to_string()),
            (
                "suggestNextPromptEnabled",
                if self.suggest_next_prompt_enabled {
                    "1".to_string()
                } else {
                    "0".to_string()
                },
            ),
            (
                "suggestNextPromptProviderId",
                self.suggest_next_prompt_provider_id.to_string(),
            ),
            (
                "suggestNextPromptModelId",
                self.suggest_next_prompt_model_id.clone(),
            ),
            (
                "notifyRunFinished",
                if self.notify_run_finished {
                    "1".to_string()
                } else {
                    "0".to_string()
                },
            ),
            (
                "notifyRunFailed",
                if self.notify_run_failed {
                    "1".to_string()
                } else {
                    "0".to_string()
                },
            ),
            (
                "notifyNeedsYou",
                if self.notify_needs_you {
                    "1".to_string()
                } else {
                    "0".to_string()
                },
            ),
            (
                "notifyDesktopEnabled",
                if self.notify_desktop_enabled {
                    "1".to_string()
                } else {
                    "0".to_string()
                },
            ),
            (
                "autoResumeTasks",
                if self.auto_resume_tasks {
                    "1".to_string()
                } else {
                    "0".to_string()
                },
            ),
        ]
    }

    /// 从数据库键值读取；缺失或损坏的单项回退默认值，避免坏数据阻塞启动。
    pub fn from_pairs(pairs: &std::collections::HashMap<String, String>) -> Self {
        let default = Self::default();
        let int_in_range = |key: &str, min: i64, max: i64, fallback: i64| {
            pairs
                .get(key)
                .and_then(|value| value.parse::<i64>().ok())
                .filter(|value| (*value >= min) && (*value <= max))
                .unwrap_or(fallback)
        };
        Self {
            default_room_permission_mode: pairs
                .get("defaultRoomPermissionMode")
                .and_then(|value| RoomPermissionMode::parse(value).ok())
                .unwrap_or(default.default_room_permission_mode),
            default_room_discussion_rounds: int_in_range(
                "defaultRoomDiscussionRounds",
                MIN_ROOM_DISCUSSION_ROUNDS,
                MAX_ROOM_DISCUSSION_ROUNDS,
                default.default_room_discussion_rounds,
            ),
            context_compression_enabled: pairs
                .get("contextCompressionEnabled")
                .map(|value| value == "1")
                .unwrap_or(default.context_compression_enabled),
            context_budget_chars: int_in_range(
                "contextBudgetChars",
                MIN_CONTEXT_BUDGET_CHARS,
                MAX_CONTEXT_BUDGET_CHARS,
                default.context_budget_chars,
            ),
            attachment_max_file_bytes: int_in_range(
                "attachmentMaxFileBytes",
                MIN_ATTACHMENT_MAX_FILE_BYTES,
                MAX_ATTACHMENT_MAX_FILE_BYTES,
                default.attachment_max_file_bytes,
            ),
            attachment_max_files_per_message: int_in_range(
                "attachmentMaxFilesPerMessage",
                MIN_ATTACHMENT_MAX_FILES_PER_MESSAGE,
                MAX_ATTACHMENT_MAX_FILES_PER_MESSAGE,
                default.attachment_max_files_per_message,
            ),
            run_timeout_secs: pairs
                .get("runTimeoutSecs")
                .and_then(|value| value.parse::<i64>().ok())
                .filter(|value| {
                    *value == 0
                        || (*value >= MIN_RUN_TIMEOUT_SECS && *value <= MAX_RUN_TIMEOUT_SECS)
                })
                // 环境变量只在设置库尚无该键时作为初始默认，之后以设置为准。
                .unwrap_or_else(initial_run_timeout_secs),
            zcode_bin_path: bin_path(pairs, "zcodeBinPath"),
            codex_bin_path: bin_path(pairs, "codexBinPath"),
            remote_access_enabled: pairs
                .get("remoteAccessEnabled")
                .map(|value| value == "1")
                .unwrap_or(default.remote_access_enabled),
            remote_access_port: int_in_range(
                "remoteAccessPort",
                MIN_REMOTE_ACCESS_PORT,
                MAX_REMOTE_ACCESS_PORT,
                default.remote_access_port,
            ),
            suggest_next_prompt_enabled: pairs
                .get("suggestNextPromptEnabled")
                .map(|value| value == "1")
                .unwrap_or(default.suggest_next_prompt_enabled),
            suggest_next_prompt_provider_id: int_in_range(
                "suggestNextPromptProviderId",
                0,
                i64::MAX,
                0,
            ),
            suggest_next_prompt_model_id: pairs
                .get("suggestNextPromptModelId")
                .map(|value| value.trim().to_string())
                .filter(|value| value.chars().count() <= MAX_SUGGESTION_MODEL_ID_CHARS)
                .unwrap_or_default(),
            notify_run_finished: pairs
                .get("notifyRunFinished")
                .map(|value| value == "1")
                .unwrap_or(default.notify_run_finished),
            notify_run_failed: pairs
                .get("notifyRunFailed")
                .map(|value| value == "1")
                .unwrap_or(default.notify_run_failed),
            notify_needs_you: pairs
                .get("notifyNeedsYou")
                .map(|value| value == "1")
                .unwrap_or(default.notify_needs_you),
            notify_desktop_enabled: pairs
                .get("notifyDesktopEnabled")
                .map(|value| value == "1")
                .unwrap_or(default.notify_desktop_enabled),
            auto_resume_tasks: pairs
                .get("autoResumeTasks")
                .map(|value| value == "1")
                .unwrap_or(default.auto_resume_tasks),
        }
    }
}

/// 运行时长初始默认：`MOON_RUN_TIMEOUT_SECS` 派生值（未设置时 1800，`0` 映射为不限制）。
pub fn initial_run_timeout_secs() -> i64 {
    match crate::adapters::run_timeout_from_env() {
        Some(timeout) => timeout.as_secs().min(i64::MAX as u64) as i64,
        None => 0,
    }
}

/// `GET /api/settings` 响应；设置本身包含可编辑的运行时长。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettingsResponse {
    pub settings: AppSettings,
}

/// 对部分更新做全量校验；未知键或非法值都拒绝，返回基于当前值的新设置。
pub fn apply_patch(current: &AppSettings, patch: &Value) -> AppResult<AppSettings> {
    let Some(map) = patch.as_object() else {
        return Err(AppError::validation("设置请求体必须是 JSON 对象"));
    };

    let mut next = current.clone();
    for (key, value) in map {
        match key.as_str() {
            "defaultRoomPermissionMode" => {
                let text = value
                    .as_str()
                    .ok_or_else(|| AppError::validation("defaultRoomPermissionMode 必须是字符串"))?;
                next.default_room_permission_mode = RoomPermissionMode::parse(text)?;
            }
            "defaultRoomDiscussionRounds" => {
                next.default_room_discussion_rounds = parse_int(
                    value,
                    key,
                    MIN_ROOM_DISCUSSION_ROUNDS,
                    MAX_ROOM_DISCUSSION_ROUNDS,
                )?;
            }
            "contextCompressionEnabled" => {
                next.context_compression_enabled = value
                    .as_bool()
                    .ok_or_else(|| AppError::validation("contextCompressionEnabled 必须是布尔值"))?;
            }
            "contextBudgetChars" => {
                next.context_budget_chars = parse_int(
                    value,
                    key,
                    MIN_CONTEXT_BUDGET_CHARS,
                    MAX_CONTEXT_BUDGET_CHARS,
                )?;
            }
            "attachmentMaxFileBytes" => {
                next.attachment_max_file_bytes = parse_int(
                    value,
                    key,
                    MIN_ATTACHMENT_MAX_FILE_BYTES,
                    MAX_ATTACHMENT_MAX_FILE_BYTES,
                )?;
            }
            "attachmentMaxFilesPerMessage" => {
                next.attachment_max_files_per_message = parse_int(
                    value,
                    key,
                    MIN_ATTACHMENT_MAX_FILES_PER_MESSAGE,
                    MAX_ATTACHMENT_MAX_FILES_PER_MESSAGE,
                )?;
            }
            "runTimeoutSecs" => {
                next.run_timeout_secs = parse_run_timeout_setting(value)?;
            }
            "zcodeBinPath" => {
                next.zcode_bin_path = parse_bin_path(value, key)?;
            }
            "codexBinPath" => {
                next.codex_bin_path = parse_bin_path(value, key)?;
            }
            "remoteAccessEnabled" => {
                next.remote_access_enabled = value
                    .as_bool()
                    .ok_or_else(|| AppError::validation("remoteAccessEnabled 必须是布尔值"))?;
            }
            "remoteAccessPort" => {
                next.remote_access_port = parse_int(
                    value,
                    key,
                    MIN_REMOTE_ACCESS_PORT,
                    MAX_REMOTE_ACCESS_PORT,
                )?;
            }
            "suggestNextPromptEnabled" => {
                next.suggest_next_prompt_enabled = value
                    .as_bool()
                    .ok_or_else(|| AppError::validation("suggestNextPromptEnabled 必须是布尔值"))?;
            }
            "suggestNextPromptProviderId" => {
                next.suggest_next_prompt_provider_id =
                    parse_int(value, key, 0, i64::MAX)?;
            }
            "suggestNextPromptModelId" => {
                next.suggest_next_prompt_model_id = parse_suggestion_model_id(value)?;
            }
            "notifyRunFinished" => {
                next.notify_run_finished = value
                    .as_bool()
                    .ok_or_else(|| AppError::validation("notifyRunFinished 必须是布尔值"))?;
            }
            "notifyRunFailed" => {
                next.notify_run_failed = value
                    .as_bool()
                    .ok_or_else(|| AppError::validation("notifyRunFailed 必须是布尔值"))?;
            }
            "notifyNeedsYou" => {
                next.notify_needs_you = value
                    .as_bool()
                    .ok_or_else(|| AppError::validation("notifyNeedsYou 必须是布尔值"))?;
            }
            "notifyDesktopEnabled" => {
                next.notify_desktop_enabled = value
                    .as_bool()
                    .ok_or_else(|| AppError::validation("notifyDesktopEnabled 必须是布尔值"))?;
            }
            "autoResumeTasks" => {
                next.auto_resume_tasks = value
                    .as_bool()
                    .ok_or_else(|| AppError::validation("autoResumeTasks 必须是布尔值"))?;
            }
            other => {
                return Err(AppError::validation(format!("未知设置项：{other}")));
            }
        }
    }
    Ok(next)
}

/// 建议模型 id：去首尾空白，空串表示未选，超长拒绝。
fn parse_suggestion_model_id(value: &Value) -> AppResult<String> {
    let text = value
        .as_str()
        .ok_or_else(|| AppError::validation("suggestNextPromptModelId 必须是字符串"))?;
    let trimmed = text.trim();
    if trimmed.chars().count() > MAX_SUGGESTION_MODEL_ID_CHARS {
        return Err(AppError::validation(format!(
            "suggestNextPromptModelId 不能超过 {MAX_SUGGESTION_MODEL_ID_CHARS} 个字符"
        )));
    }
    Ok(trimmed.to_string())
}

fn parse_bin_path(value: &Value, key: &str) -> AppResult<String> {
    let text = value
        .as_str()
        .ok_or_else(|| AppError::validation(format!("{key} 必须是字符串")))?;
    let trimmed = text.trim();
    if trimmed.chars().count() > MAX_BIN_PATH_CHARS {
        return Err(AppError::validation(format!(
            "{key} 不能超过 {MAX_BIN_PATH_CHARS} 个字符"
        )));
    }
    Ok(trimmed.to_string())
}

fn bin_path(pairs: &std::collections::HashMap<String, String>, key: &str) -> String {
    pairs
        .get(key)
        .map(|value| value.trim().to_string())
        .filter(|value| value.chars().count() <= MAX_BIN_PATH_CHARS)
        .unwrap_or_default()
}

fn parse_int(value: &Value, key: &str, min: i64, max: i64) -> AppResult<i64> {
    let number = value
        .as_i64()
        .or_else(|| {
            value
                .as_f64()
                .filter(|number| number.fract() == 0.0)
                .map(|number| number as i64)
        })
        .ok_or_else(|| AppError::validation(format!("{key} 必须是整数")))?;
    if number < min || number > max {
        return Err(AppError::validation(format!(
            "{key} 必须在 {min} 到 {max} 之间"
        )));
    }
    Ok(number)
}

/// `0` 表示不限制，其余必须在 60–86400 秒之间。
fn parse_run_timeout_setting(value: &Value) -> AppResult<i64> {
    let number = parse_int(value, "runTimeoutSecs", i64::MIN, i64::MAX)?;
    if number != 0 && (number < MIN_RUN_TIMEOUT_SECS || number > MAX_RUN_TIMEOUT_SECS) {
        return Err(AppError::validation(format!(
            "runTimeoutSecs 必须为 0（不限制）或在 {MIN_RUN_TIMEOUT_SECS} 到 {MAX_RUN_TIMEOUT_SECS} 之间"
        )));
    }
    Ok(number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_are_stable() {
        let settings = AppSettings::default();
        assert_eq!(
            settings.default_room_permission_mode,
            RoomPermissionMode::Auto
        );
        assert_eq!(settings.default_room_discussion_rounds, 5);
        assert!(settings.context_compression_enabled);
        assert_eq!(settings.context_budget_chars, 24_000);
        assert_eq!(settings.attachment_max_file_bytes, 26_214_400);
        assert_eq!(settings.attachment_max_files_per_message, 10);
        assert!(!settings.remote_access_enabled);
        assert_eq!(settings.remote_access_port, 8_443);
        assert!(!settings.suggest_next_prompt_enabled);
        assert_eq!(settings.suggest_next_prompt_provider_id, 0);
        assert_eq!(settings.suggest_next_prompt_model_id, "");
        assert!(settings.auto_resume_tasks);
    }

    #[test]
    fn patch_accepts_all_known_keys() {
        let next = apply_patch(
            &AppSettings::default(),
            &json!({
                "defaultRoomPermissionMode": "plan",
                "defaultRoomDiscussionRounds": 8,
                "contextCompressionEnabled": false,
                "contextBudgetChars": 8000,
                "attachmentMaxFileBytes": 1048576,
                "attachmentMaxFilesPerMessage": 3,
                "remoteAccessEnabled": true,
                "remoteAccessPort": 9443,
                "suggestNextPromptEnabled": true,
                "suggestNextPromptProviderId": 7,
                "suggestNextPromptModelId": "  deepseek-v4.1-flash  ",
                "autoResumeTasks": false,
            }),
        )
        .unwrap();
        assert_eq!(next.default_room_permission_mode, RoomPermissionMode::Plan);
        assert_eq!(next.default_room_discussion_rounds, 8);
        assert!(!next.context_compression_enabled);
        assert_eq!(next.context_budget_chars, 8_000);
        assert_eq!(next.attachment_max_file_bytes, 1_048_576);
        assert_eq!(next.attachment_max_files_per_message, 3);
        assert!(next.remote_access_enabled);
        assert_eq!(next.remote_access_port, 9_443);
        assert!(next.suggest_next_prompt_enabled);
        assert_eq!(next.suggest_next_prompt_provider_id, 7);
        assert_eq!(next.suggest_next_prompt_model_id, "deepseek-v4.1-flash");
        assert!(!next.auto_resume_tasks);
    }

    #[test]
    fn patch_rejects_unknown_and_out_of_range_values() {
        let current = AppSettings::default();
        assert!(apply_patch(&current, &json!({"unknownKey": 1})).is_err());
        assert!(apply_patch(&current, &json!({"defaultRoomPermissionMode": "nope"})).is_err());
        assert!(apply_patch(&current, &json!({"defaultRoomDiscussionRounds": 0})).is_err());
        assert!(apply_patch(&current, &json!({"defaultRoomDiscussionRounds": 51})).is_err());
        assert!(apply_patch(&current, &json!({"contextBudgetChars": 1999})).is_err());
        assert!(apply_patch(&current, &json!({"attachmentMaxFileBytes": 1024})).is_err());
        assert!(apply_patch(&current, &json!({"attachmentMaxFilesPerMessage": 21})).is_err());
        assert!(apply_patch(&current, &json!({"contextCompressionEnabled": "yes"})).is_err());
        assert!(apply_patch(&current, &json!({"remoteAccessEnabled": "yes"})).is_err());
        assert!(apply_patch(&current, &json!({"remoteAccessPort": 1023})).is_err());
        assert!(apply_patch(&current, &json!({"remoteAccessPort": 65536})).is_err());
        assert!(apply_patch(&current, &json!({"suggestNextPromptEnabled": "yes"})).is_err());
        assert!(apply_patch(&current, &json!({"suggestNextPromptProviderId": -1})).is_err());
        assert!(apply_patch(&current, &json!({"suggestNextPromptModelId": 42})).is_err());
        assert!(apply_patch(&current, &json!({"autoResumeTasks": "yes"})).is_err());
        let overlong = "m".repeat(MAX_SUGGESTION_MODEL_ID_CHARS + 1);
        assert!(apply_patch(&current, &json!({"suggestNextPromptModelId": overlong})).is_err());
    }

    #[test]
    fn pair_round_trip_preserves_values() {
        let settings = AppSettings {
            default_room_permission_mode: RoomPermissionMode::Full,
            default_room_discussion_rounds: 9,
            context_compression_enabled: false,
            context_budget_chars: 12_345,
            attachment_max_file_bytes: 2_000_000,
            attachment_max_files_per_message: 4,
            run_timeout_secs: 1_800,
            zcode_bin_path: r"D:\ZCode\ZCode.exe".to_string(),
            codex_bin_path: r"D:\tools\codex.exe".to_string(),
            remote_access_enabled: true,
            remote_access_port: 9_443,
            suggest_next_prompt_enabled: true,
            suggest_next_prompt_provider_id: 3,
            suggest_next_prompt_model_id: "deepseek-v4.1-flash".to_string(),
            notify_run_finished: true,
            notify_run_failed: true,
            notify_needs_you: true,
            notify_desktop_enabled: true,
            auto_resume_tasks: false,
        };
        let mut pairs = std::collections::HashMap::new();
        for (key, value) in settings.to_pairs() {
            pairs.insert(key.to_string(), value);
        }
        assert_eq!(AppSettings::from_pairs(&pairs), settings);
    }

    #[test]
    fn bin_path_patch_trims_and_rejects_overlong_values() {
        let current = AppSettings::default();
        let trimmed = apply_patch(&current, &json!({ "zcodeBinPath": "  D:\\ZCode\\ZCode.exe  " }))
            .unwrap();
        assert_eq!(trimmed.zcode_bin_path, r"D:\ZCode\ZCode.exe");
        assert_eq!(trimmed.codex_bin_path, "");

        let cleared = apply_patch(&trimmed, &json!({ "zcodeBinPath": "  " })).unwrap();
        assert_eq!(cleared.zcode_bin_path, "");

        let overlong = "x".repeat(MAX_BIN_PATH_CHARS + 1);
        assert!(apply_patch(&current, &json!({ "codexBinPath": overlong })).is_err());
        assert!(apply_patch(&current, &json!({ "codexBinPath": 42 })).is_err());
    }
}
