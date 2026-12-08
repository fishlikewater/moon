//! 智能体工作方法与长期记忆。
//!
//! 文件布局固定为 `<data>/agents/<agentId>/AGENTS.md` 与 `MEMORY.md`：
//! 不接受调用方传入路径，缺失文件视为空，任何符号链接一律拒绝。
//! 内容在进入 system prompt 前按字符预算截断，避免坏文件阻断运行。

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::domain::agent::Agent;
use crate::domain::memory::AgentMemoryEntry;
use crate::domain::room::Room;
use crate::error::{AppError, AppResult, ErrorCode};

/// 单文件字符上限。
pub const PROFILE_FILE_CHARS: usize = 8_000;
/// 组合后的 system prompt 字符上限。
pub const PROFILE_COMBINED_CHARS: usize = 20_000;
/// 截断标记；与内容一起返回，不计入上限。
pub const PROFILE_TRUNCATION_MARKER: &str = "\n…（内容已截断）";

#[derive(Debug, Clone, Copy)]
pub struct AgentProfileLimits {
    pub file_chars: usize,
    pub combined_chars: usize,
}

pub const PROFILE_LIMITS: AgentProfileLimits = AgentProfileLimits {
    file_chars: PROFILE_FILE_CHARS,
    combined_chars: PROFILE_COMBINED_CHARS,
};

/// 单个 profile 文件的返回结构与 API 契约。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileFile {
    pub path: String,
    pub content: String,
    /// 实际内容字符数；读取时被截断则等于上限（标记不计入）。
    pub chars: usize,
    pub limit: usize,
}

impl ProfileFile {
    fn empty(path: PathBuf) -> Self {
        Self {
            path: path.to_string_lossy().into_owned(),
            content: String::new(),
            chars: 0,
            limit: PROFILE_FILE_CHARS,
        }
    }

    fn from_content(path: &Path, content: String) -> Self {
        let (content, chars) = truncate_chars(content, PROFILE_FILE_CHARS);
        Self {
            path: path.to_string_lossy().into_owned(),
            content,
            chars,
            limit: PROFILE_FILE_CHARS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentProfile {
    pub rules: ProfileFile,
    pub memory: ProfileFile,
}

#[derive(Debug, Clone)]
pub struct AgentProfileService {
    root: PathBuf,
}

/// profile 根目录由 `storage_root` 的父目录派生；父目录为空时退回其下。
pub fn profiles_root(storage_root: &Path) -> PathBuf {
    match storage_root.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("agents"),
        _ => storage_root.join("agents"),
    }
}

impl AgentProfileService {
    pub fn new(storage_root: impl AsRef<Path>) -> Self {
        Self {
            root: profiles_root(storage_root.as_ref()),
        }
    }

    /// 智能体 profile 目录；只用于展示与测试，不接受任意路径。
    pub fn home_dir(&self, agent_id: i64) -> PathBuf {
        self.root.join(agent_id.to_string())
    }

    /// 不读文件系统的空 profile；内置主持人等跳过 profile 的路径使用。
    pub fn empty(&self, agent_id: i64) -> AgentProfile {
        let home = self.home_dir(agent_id);
        AgentProfile {
            rules: ProfileFile::empty(home.join("AGENTS.md")),
            memory: ProfileFile::empty(home.join("MEMORY.md")),
        }
    }

    pub async fn load(&self, agent_id: i64) -> AppResult<AgentProfile> {
        validate_agent_id(agent_id)?;
        ensure_not_symlink(&self.root, "profile 根目录")?;
        let home = self.home_dir(agent_id);
        ensure_not_symlink(&home, "智能体 profile 目录")?;
        let rules = read_profile_file(&home.join("AGENTS.md"), "工作方法").await?;
        let memory = read_profile_file(&home.join("MEMORY.md"), "长期记忆").await?;
        Ok(AgentProfile { rules, memory })
    }

    /// 保存指定的 section；至少一项，未提供的 section 保持原值。
    pub async fn save(
        &self,
        agent_id: i64,
        rules: Option<String>,
        memory: Option<String>,
    ) -> AppResult<AgentProfile> {
        validate_agent_id(agent_id)?;
        if rules.is_none() && memory.is_none() {
            return Err(AppError::validation("至少提供 rules 或 memory"));
        }
        for (content, label) in [(&rules, "工作方法"), (&memory, "长期记忆")] {
            if let Some(content) = content {
                if content.chars().count() > PROFILE_FILE_CHARS {
                    return Err(AppError::validation(format!(
                        "{label}超过 {PROFILE_FILE_CHARS} 字符上限"
                    )));
                }
            }
        }

        ensure_not_symlink(&self.root, "profile 根目录")?;
        let home = self.home_dir(agent_id);
        ensure_not_symlink(&home, "智能体 profile 目录")?;
        tokio::fs::create_dir_all(&home).await.map_err(|error| {
            AppError::with_source(
                ErrorCode::InternalError,
                "无法创建智能体 profile 目录",
                error,
            )
        })?;
        ensure_not_symlink(&home, "智能体 profile 目录")?;

        if let Some(content) = rules {
            write_profile_file(&home.join("AGENTS.md"), &content, "工作方法").await?;
        }
        if let Some(content) = memory {
            write_profile_file(&home.join("MEMORY.md"), &content, "长期记忆").await?;
        }
        self.load(agent_id).await
    }
}

/// 组合 system prompt：无 profile 时与既有身份/人设文本逐字一致。
pub fn compose_system_prompt(
    room: &Room,
    agent: &Agent,
    profile: &AgentProfile,
    memories: &[AgentMemoryEntry],
) -> String {
    let base = base_system_prompt(room, agent);
    if agent.builtin_role.is_some() {
        return base;
    }

    let mut composed = base;
    if !profile.rules.content.trim().is_empty() {
        composed.push_str("\n\n## 工作方法\n");
        composed.push_str(&profile.rules.content);
    }
    if !profile.memory.content.trim().is_empty() {
        composed.push_str("\n\n## 长期记忆\n");
        composed.push_str(&profile.memory.content);
    }
    let entries: Vec<&str> = memories
        .iter()
        .map(|entry| entry.content.trim())
        .filter(|content| !content.is_empty())
        .collect();
    if !entries.is_empty() {
        composed.push_str("\n\n## 受控记忆\n");
        for (index, content) in entries.iter().enumerate() {
            if index > 0 {
                composed.push('\n');
            }
            composed.push_str("- ");
            composed.push_str(content);
        }
    }
    truncate_composed(composed)
}

/// 现有三行身份文本；保持逐字不变。
pub fn base_system_prompt(room: &Room, agent: &Agent) -> String {
    format!(
        "你是房间「{}」中的智能体「{}」。\n人设：{}",
        room.name, agent.name, agent.persona
    )
}

fn validate_agent_id(agent_id: i64) -> AppResult<()> {
    if agent_id <= 0 {
        return Err(AppError::validation("智能体 id 必须是正整数"));
    }
    Ok(())
}

fn ensure_not_symlink(path: &Path, label: &str) -> AppResult<()> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(AppError::constraint(format!(
            "{label}不允许符号链接"
        ))),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AppError::with_source(
            ErrorCode::InternalError,
            format!("无法检查{label}"),
            error,
        )),
    }
}

async fn read_profile_file(path: &Path, label: &str) -> AppResult<ProfileFile> {
    ensure_not_symlink(path, label)?;
    match tokio::fs::read_to_string(path).await {
        Ok(content) => Ok(ProfileFile::from_content(path, content)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(ProfileFile::empty(path.to_path_buf()))
        }
        Err(error) => {
            tracing::warn!(
                section = label,
                error = %error,
                "读取智能体 profile 失败，按空内容处理"
            );
            Ok(ProfileFile::empty(path.to_path_buf()))
        }
    }
}

async fn write_profile_file(path: &Path, content: &str, label: &str) -> AppResult<()> {
    ensure_not_symlink(path, label)?;
    let temp = path.with_extension("md.tmp");
    ensure_not_symlink(&temp, &format!("{label}临时文件"))?;
    tokio::fs::write(&temp, content.as_bytes())
        .await
        .map_err(|error| {
            AppError::with_source(ErrorCode::InternalError, format!("无法写入{label}"), error)
        })?;

    // Windows 的 rename 不覆盖已有文件；先移除目标再重命名。
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(AppError::with_source(
                ErrorCode::InternalError,
                format!("无法替换{label}"),
                error,
            ));
        }
    }
    if let Err(error) = tokio::fs::rename(&temp, path).await {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(AppError::with_source(
            ErrorCode::InternalError,
            format!("无法保存{label}"),
            error,
        ));
    }
    Ok(())
}

fn truncate_chars(content: String, limit: usize) -> (String, usize) {
    let chars = content.chars().count();
    if chars > limit {
        let mut truncated: String = content.chars().take(limit).collect();
        truncated.push_str(PROFILE_TRUNCATION_MARKER);
        (truncated, limit)
    } else {
        (content, chars)
    }
}

fn truncate_composed(content: String) -> String {
    let chars = content.chars().count();
    if chars > PROFILE_COMBINED_CHARS {
        let mut truncated: String = content.chars().take(PROFILE_COMBINED_CHARS).collect();
        truncated.push_str(PROFILE_TRUNCATION_MARKER);
        truncated
    } else {
        content
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::agent::{AgentStatus, BuiltinAgentRole, HarnessKind};
    use crate::domain::room::{RoomPermissionMode, RoomNoMentionMode, RoomType};

    fn room(name: &str) -> Room {
        Room {
            id: 1,
            name: name.to_string(),
            workspace_dir: String::from("/tmp/moon"),
            workspace_dirs: vec![String::from("/tmp/moon")],
            moderator_agent_id: None,
            member_ids: Vec::new(),
            no_mention_mode: RoomNoMentionMode::Mentioned,
            discussion_max_rounds: 5,
            permission_mode: RoomPermissionMode::Auto,
            created_at: 0,
            archived_at: None,
            last_activity_at: None,
            room_type: RoomType::Group,
        }
    }

    fn agent(id: i64, name: &str, persona: &str) -> Agent {
        Agent {
            id,
            name: name.to_string(),
            persona: persona.to_string(),
            harness: HarnessKind::Fake,
            model_config: None,
            builtin_role: None,
            custom_harness_id: None,
            workspace_dir: None,
            skills: None,
            status: AgentStatus::Active,
            created_at: 0,
        }
    }

    fn builtin_agent(id: i64, name: &str) -> Agent {
        Agent {
            builtin_role: Some(BuiltinAgentRole::Moderator),
            ..agent(id, name, "主持人的人设")
        }
    }

    fn base_prompt(room_name: &str, agent_name: &str, persona: &str) -> String {
        format!("你是房间「{room_name}」中的智能体「{agent_name}」。\n人设：{persona}")
    }

    fn memory_entry(id: i64, content: &str) -> AgentMemoryEntry {
        AgentMemoryEntry {
            id,
            agent_id: 1,
            content: content.to_string(),
            source: "api".to_string(),
            run_id: None,
            created_by: None,
            created_at: 1,
            revoked_at: None,
            revoke_reason: None,
        }
    }

    #[tokio::test]
    async fn controlled_memory_appends_section_after_profile_memory() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        service
            .save(1, None, Some("人工记忆".into()))
            .await
            .unwrap();
        let profile = service.load(1).await.unwrap();
        let composed = compose_system_prompt(
            &room("书房"),
            &agent(1, "管家", "管家的人设"),
            &profile,
            &[memory_entry(1, "受控一"), memory_entry(2, "受控二")],
        );

        let memory_at = composed.find("## 长期记忆").expect("memory heading");
        let controlled_at = composed.find("## 受控记忆").expect("controlled heading");
        assert!(memory_at < controlled_at);
        assert!(composed.contains("- 受控一\n- 受控二"));
    }

    #[tokio::test]
    async fn controlled_memory_skips_blank_entries() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        let profile = service.empty(1);
        let composed = compose_system_prompt(
            &room("书房"),
            &agent(1, "管家", "管家的人设"),
            &profile,
            &[memory_entry(1, "   ")],
        );
        assert_eq!(composed, base_prompt("书房", "管家", "管家的人设"));
        assert!(!composed.contains("## 受控记忆"));
    }

    #[tokio::test]
    async fn controlled_memory_does_not_apply_to_builtin_agent() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        let profile = service.empty(9);
        let composed = compose_system_prompt(
            &room("书房"),
            &builtin_agent(9, "主持人"),
            &profile,
            &[memory_entry(1, "主持人不应看到")],
        );
        assert_eq!(composed, base_prompt("书房", "主持人", "主持人的人设"));
    }

    #[tokio::test]
    async fn missing_files_keep_original_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        let profile = service.load(1).await.unwrap();
        let composed = compose_system_prompt(&room("书房"), &agent(1, "管家", "管家的人设"), &profile, &[]);
        assert_eq!(composed, base_prompt("书房", "管家", "管家的人设"));
    }

    #[tokio::test]
    async fn appends_rules_and_memory_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        service
            .save(1, Some("先读代码".into()), Some("记住用户偏好".into()))
            .await
            .unwrap();

        let profile = service.load(1).await.unwrap();
        let composed = compose_system_prompt(&room("书房"), &agent(1, "管家", "管家的人设"), &profile, &[]);
        let base = base_prompt("书房", "管家", "管家的人设");
        assert!(composed.starts_with(&base));
        let rules_at = composed.find("## 工作方法").expect("rules heading");
        let rules_text_at = composed.find("先读代码").expect("rules body");
        let memory_at = composed.find("## 长期记忆").expect("memory heading");
        let memory_text_at = composed.find("记住用户偏好").expect("memory body");
        assert!(rules_at < rules_text_at);
        assert!(rules_text_at < memory_at);
        assert!(memory_at < memory_text_at);
    }

    #[tokio::test]
    async fn oversized_file_is_truncated_with_marker() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        let home = service.home_dir(1);
        tokio::fs::create_dir_all(&home).await.unwrap();
        tokio::fs::write(home.join("AGENTS.md"), "a".repeat(8_001))
            .await
            .unwrap();

        let profile = service.load(1).await.unwrap();
        assert_eq!(profile.rules.chars, PROFILE_FILE_CHARS);
        assert!(profile.rules.content.ends_with(PROFILE_TRUNCATION_MARKER));
        assert_eq!(
            profile.rules.content.chars().count(),
            PROFILE_FILE_CHARS + PROFILE_TRUNCATION_MARKER.chars().count()
        );
    }

    #[tokio::test]
    async fn combined_prompt_is_truncated_with_marker() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        let profile = service.empty(1);
        let long_persona = "人".repeat(PROFILE_COMBINED_CHARS + 100);
        let composed = compose_system_prompt(
            &room("书房"),
            &agent(1, "管家", &long_persona),
            &profile,
            &[],
        );
        assert_eq!(
            composed.chars().count(),
            PROFILE_COMBINED_CHARS + PROFILE_TRUNCATION_MARKER.chars().count()
        );
        assert!(composed.ends_with(PROFILE_TRUNCATION_MARKER));
    }

    #[tokio::test]
    async fn builtin_agent_skips_profile() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        service
            .save(9, Some("主持人不应看到这段".into()), None)
            .await
            .unwrap();

        let profile = service.load(9).await.unwrap();
        let composed = compose_system_prompt(&room("书房"), &builtin_agent(9, "主持人"), &profile, &[]);
        assert_eq!(composed, base_prompt("书房", "主持人", "主持人的人设"));
    }

    #[tokio::test]
    async fn rejects_oversized_write() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        let error = service
            .save(1, Some("x".repeat(8_001)), None)
            .await
            .expect_err("oversized write must fail");
        assert_eq!(error.code, ErrorCode::ValidationFailed);
    }

    #[tokio::test]
    async fn rejects_empty_save() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        let error = service
            .save(1, None, None)
            .await
            .expect_err("empty save must fail");
        assert_eq!(error.code, ErrorCode::ValidationFailed);
    }

    #[tokio::test]
    async fn save_creates_directories_and_roundtrips_utf8() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        let saved = service
            .save(7, Some("规则：先读代码".into()), Some("记忆：用户偏好中文".into()))
            .await
            .unwrap();
        assert_eq!(saved.rules.content, "规则：先读代码");
        assert_eq!(saved.memory.content, "记忆：用户偏好中文");
        assert!(saved
            .rules
            .path
            .replace('\\', "/")
            .ends_with("agents/7/AGENTS.md"));

        let bytes = tokio::fs::read(service.home_dir(7).join("AGENTS.md"))
            .await
            .unwrap();
        assert_eq!(std::str::from_utf8(&bytes).unwrap(), "规则：先读代码");

        let reloaded = service.load(7).await.unwrap();
        assert_eq!(reloaded.rules.content, "规则：先读代码");
        assert_eq!(reloaded.rules.chars, 7);
    }

    #[tokio::test]
    async fn rejects_invalid_agent_id() {
        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        let error = service.load(0).await.expect_err("zero id must fail");
        assert_eq!(error.code, ErrorCode::ValidationFailed);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_symlinked_profile_file() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        let home = service.home_dir(1);
        tokio::fs::create_dir_all(&home).await.unwrap();
        let outside = dir.path().join("outside.md");
        tokio::fs::write(&outside, "secret").await.unwrap();
        symlink(&outside, home.join("AGENTS.md")).unwrap();

        let error = service
            .load(1)
            .await
            .expect_err("symlink read must fail");
        assert_eq!(error.code, ErrorCode::ConstraintViolation);

        let error = service
            .save(1, Some("new".into()), None)
            .await
            .expect_err("symlink write must fail");
        assert_eq!(error.code, ErrorCode::ConstraintViolation);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_symlinked_agent_dir() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let service = AgentProfileService::new(dir.path().join("sessions"));
        let outside = dir.path().join("outside");
        tokio::fs::create_dir_all(&outside).await.unwrap();
        tokio::fs::create_dir_all(dir.path().join("agents"))
            .await
            .unwrap();
        symlink(&outside, service.home_dir(1)).unwrap();

        let error = service
            .load(1)
            .await
            .expect_err("symlinked agent dir must fail");
        assert_eq!(error.code, ErrorCode::ConstraintViolation);
    }
}
