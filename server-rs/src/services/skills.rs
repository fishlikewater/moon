//! 房间主工作区技能（`.agents/skills/*/SKILL.md`）的只读发现与读取。
//!
//! 技能根严格取房间主工作区 `workspace_dirs[0]`，不合并成员工作区或附加目录。
//! 扫描与读取都 fail closed：符号链接、非目录、不可读项与越界路径一律跳过或拒绝。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::store::RoomStore;

/// 最多返回的技能条数。
pub const MAX_SKILLS: usize = 20;
/// 渲染索引的最大字符数；超过后按顺序截断。
pub const MAX_INDEX_CHARS: usize = 4096;
/// 单个 `SKILL.md` 的最大字节数。
pub const MAX_SKILL_BYTES: u64 = 64 * 1024;
/// 描述最多保留的字符数。
pub const MAX_DESCRIPTION_CHARS: usize = 200;
/// 提示词中技能索引段的标题行。
pub const SKILL_INDEX_HEADER: &str =
    "可用技能（仅索引；需要时用文件工具读取对应 SKILL.md 全文）：";

const SKILLS_DIR: &str = ".agents/skills";
const SKILL_FILE: &str = "SKILL.md";
/// 只在前 60 行内查找描述。
const DESCRIPTION_SCAN_LINES: usize = 60;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSummary {
    /// 技能目录名，不采用 frontmatter 中的 `name`。
    pub name: String,
    /// 一句描述；无法解析时为空串。
    pub description: String,
    /// `SKILL.md` 的绝对路径（canonicalize 后）。
    pub path: String,
    /// `SKILL.md` 全文的 Unicode 字符数。
    pub chars: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSkills {
    pub room_id: i64,
    /// 主工作区目录。
    pub workspace_dir: String,
    /// 主工作区存在且是目录。
    pub available: bool,
    /// `<workspace>/.agents/skills` 存在且是目录。
    pub exists: bool,
    pub skills: Vec<SkillSummary>,
    /// 发现总数（截断前）。
    pub total: usize,
    /// 超过 20 条或索引超过 4096 字符时为 true。
    pub truncated: bool,
    /// `render_skill_index` 渲染结果的字符数。
    pub index_chars: usize,
    /// 技能条数上限。
    pub limit: usize,
    /// 单个 `SKILL.md` 字节上限。
    pub max_skill_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillContent {
    pub name: String,
    /// `SKILL.md` 的绝对路径（canonicalize 后）。
    pub path: String,
    pub content: String,
    /// 全文的 Unicode 字符数。
    pub chars: usize,
    /// 单文件字节上限。
    pub limit: u64,
}

/// 列出房间主工作区的技能；缺工作区或缺技能目录时返回 200 空态。
pub async fn list_room_skills(rooms: &RoomStore, room_id: i64) -> AppResult<RoomSkills> {
    list_room_skills_with_binding(rooms, room_id, None).await
}

/// 按智能体绑定列出房间技能。
///
/// `binding` 为 `None` 时返回全部；`Some([])` 不返回任何技能；
/// `Some(names)` 只保留同名技能。过滤发生在排序与截断之前，
/// 因此绑定不会因为 20 条 / 4096 字符上限被挤掉。
pub async fn list_room_skills_with_binding(
    rooms: &RoomStore,
    room_id: i64,
    binding: Option<&[String]>,
) -> AppResult<RoomSkills> {
    let Some(room) = rooms.get_by_id(room_id).await? else {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    };
    let workspace_dir = room.workspace_dirs.first().cloned().unwrap_or_default();
    let available = !workspace_dir.is_empty() && is_existing_dir(Path::new(&workspace_dir)).await;
    let skills_dir = Path::new(&workspace_dir).join(SKILLS_DIR);
    let exists = available && is_existing_dir(&skills_dir).await;

    let mut discovered = if exists {
        discover_skills(&skills_dir).await
    } else {
        Vec::new()
    };
    if let Some(binding) = binding {
        let allowed: HashSet<&str> = binding.iter().map(String::as_str).collect();
        discovered.retain(|skill| allowed.contains(skill.name.as_str()));
    }
    let total = discovered.len();
    discovered.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.name.cmp(&right.name))
    });

    let mut skills: Vec<SkillSummary> = Vec::new();
    let mut index_chars = 0usize;
    let mut truncated = total > MAX_SKILLS;
    for skill in discovered.into_iter().take(MAX_SKILLS) {
        let line_chars = skill_index_line(&skill).chars().count();
        if index_chars + line_chars > MAX_INDEX_CHARS {
            truncated = true;
            break;
        }
        index_chars += line_chars;
        skills.push(skill);
    }

    Ok(RoomSkills {
        room_id,
        workspace_dir,
        available,
        exists,
        skills,
        total,
        truncated,
        index_chars,
        limit: MAX_SKILLS,
        max_skill_bytes: MAX_SKILL_BYTES,
    })
}

/// 按目录名读取房间主工作区中的 `SKILL.md` 全文。
pub async fn read_room_skill(
    rooms: &RoomStore,
    room_id: i64,
    name: &str,
) -> AppResult<SkillContent> {
    let Some(room) = rooms.get_by_id(room_id).await? else {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    };
    validate_skill_name(name)?;
    let workspace_dir = room.workspace_dirs.first().cloned().unwrap_or_default();
    if workspace_dir.is_empty() {
        return Err(AppError::not_found(format!("技能不存在：{name}")));
    }

    let skills_dir = Path::new(&workspace_dir).join(SKILLS_DIR);
    let canonical_skills = tokio::fs::canonicalize(&skills_dir)
        .await
        .map_err(|_| AppError::not_found(format!("技能不存在：{name}")))?;

    // 目录本身与目标文件都拒绝符号链接，避免借链接读到技能根之外。
    let skill_dir = skills_dir.join(name);
    let dir_metadata = tokio::fs::symlink_metadata(&skill_dir)
        .await
        .map_err(|_| AppError::not_found(format!("技能不存在：{name}")))?;
    if dir_metadata.file_type().is_symlink() || !dir_metadata.is_dir() {
        return Err(AppError::not_found(format!("技能不存在：{name}")));
    }

    let skill_path = skill_dir.join(SKILL_FILE);
    let file_metadata = tokio::fs::symlink_metadata(&skill_path)
        .await
        .map_err(|_| AppError::not_found(format!("技能不存在：{name}")))?;
    if file_metadata.file_type().is_symlink() || !file_metadata.is_file() {
        return Err(AppError::not_found(format!("技能不存在：{name}")));
    }

    let canonical_file = tokio::fs::canonicalize(&skill_path)
        .await
        .map_err(|_| AppError::not_found(format!("技能不存在：{name}")))?;
    if !canonical_file.starts_with(&canonical_skills) {
        return Err(AppError::validation("技能路径超出工作区"));
    }

    let metadata = tokio::fs::metadata(&canonical_file)
        .await
        .map_err(|_| AppError::not_found(format!("技能不存在：{name}")))?;
    if metadata.len() > MAX_SKILL_BYTES {
        return Err(AppError::validation("技能文件超过 64 KiB"));
    }
    let content = tokio::fs::read_to_string(&canonical_file)
        .await
        .map_err(|_| AppError::validation("技能文件不是 UTF-8 文本"))?;

    Ok(SkillContent {
        name: name.to_string(),
        path: canonical_file.to_string_lossy().into_owned(),
        chars: content.chars().count(),
        content,
        limit: MAX_SKILL_BYTES,
    })
}

/// 每行 `- {name}: {description} ({path})\n`；供索引展示与 M2-1b 复用。
pub fn render_skill_index(skills: &[SkillSummary]) -> String {
    let mut rendered = String::new();
    for skill in skills {
        rendered.push_str(&skill_index_line(skill));
    }
    rendered
}

/// 渲染提示词用的技能索引段：空列表返回空串，否则标题 + 索引行（无尾随换行）。
pub fn format_skill_index_section(skills: &[SkillSummary]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    format!(
        "{SKILL_INDEX_HEADER}\n{}",
        render_skill_index(skills).trim_end()
    )
}

/// 删除房间主工作区中的一个技能目录。
///
/// 只接受 `.agents/skills` 的直接子目录：名称走 `validate_skill_name`，
/// 目录本身必须是普通目录（拒绝符号链接），`SKILL.md` 必须是普通文件
/// （拒绝符号链接），canonicalize 后必须仍是技能根的直接子目录。非技能目录
/// （缺 `SKILL.md`）与非普通文件一律按不存在处理，防止误删技能根下的任意目录。
/// 删除使用 `remove_dir_all`，不跟随符号链接；兄弟技能与工作区其他文件
/// 不受影响。缺失一律按 `技能不存在：{name}` 返回 404。
pub async fn delete_room_skill(
    rooms: &RoomStore,
    room_id: i64,
    name: &str,
) -> AppResult<()> {
    let Some(room) = rooms.get_by_id(room_id).await? else {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    };
    validate_skill_name(name)?;
    let workspace_dir = room.workspace_dirs.first().cloned().unwrap_or_default();
    if workspace_dir.is_empty() {
        return Err(AppError::not_found(format!("技能不存在：{name}")));
    }

    let skills_dir = Path::new(&workspace_dir).join(SKILLS_DIR);
    let canonical_skills = tokio::fs::canonicalize(&skills_dir)
        .await
        .map_err(|_| AppError::not_found(format!("技能不存在：{name}")))?;

    let skill_dir = skills_dir.join(name);
    let dir_metadata = tokio::fs::symlink_metadata(&skill_dir)
        .await
        .map_err(|_| AppError::not_found(format!("技能不存在：{name}")))?;
    if dir_metadata.file_type().is_symlink() || !dir_metadata.is_dir() {
        return Err(AppError::not_found(format!("技能不存在：{name}")));
    }

    let skill_path = skill_dir.join(SKILL_FILE);
    let file_metadata = tokio::fs::symlink_metadata(&skill_path)
        .await
        .map_err(|_| AppError::not_found(format!("技能不存在：{name}")))?;
    if file_metadata.file_type().is_symlink() || !file_metadata.is_file() {
        return Err(AppError::not_found(format!("技能不存在：{name}")));
    }

    let canonical_dir = tokio::fs::canonicalize(&skill_dir)
        .await
        .map_err(|_| AppError::not_found(format!("技能不存在：{name}")))?;
    if canonical_dir == canonical_skills
        || !canonical_dir.starts_with(&canonical_skills)
        || canonical_dir.parent() != Some(canonical_skills.as_path())
    {
        return Err(AppError::validation("技能路径超出工作区"));
    }

    tokio::fs::remove_dir_all(&canonical_dir)
        .await
        .map_err(|_| AppError::internal("删除技能失败"))?;
    Ok(())
}

/// 读取房间技能并渲染为提示词索引段；失败只记 warn 并返回空串，不阻塞运行。
///
/// `binding` 语义同 `list_room_skills_with_binding`；空结果渲染为空串。
pub async fn room_skill_index(
    rooms: &RoomStore,
    room_id: i64,
    binding: Option<&[String]>,
) -> String {
    match list_room_skills_with_binding(rooms, room_id, binding).await {
        Ok(room_skills) => format_skill_index_section(&room_skills.skills),
        Err(error) => {
            tracing::warn!(
                event = "skill_index_unavailable",
                room_id,
                error = %error.message,
                "room skill index unavailable for prompt"
            );
            String::new()
        }
    }
}

/// 归一化智能体技能绑定：trim、校验、去重保序，最多 20 个。
pub fn normalize_skill_binding(names: &[String]) -> AppResult<Vec<String>> {
    let mut normalized: Vec<String> = Vec::new();
    for raw in names {
        let name = raw.trim();
        if name.is_empty() {
            return Err(AppError::validation("技能名称不能为空"));
        }
        if name.len() > 128
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            return Err(AppError::validation(format!("技能名称非法：{name}")));
        }
        if !normalized.iter().any(|existing| existing == name) {
            normalized.push(name.to_string());
        }
    }
    if normalized.len() > MAX_SKILLS {
        return Err(AppError::validation("最多绑定 20 个技能"));
    }
    Ok(normalized)
}

fn skill_index_line(skill: &SkillSummary) -> String {
    format!("- {}: {} ({})\n", skill.name, skill.description, skill.path)
}

/// 解析技能描述：前 60 行中 `description:` 优先，否则回退到首个有效文本行。
pub fn parse_skill_description(content: &str) -> String {
    let mut fallback: Option<String> = None;
    for line in content.lines().take(DESCRIPTION_SCAN_LINES) {
        let trimmed = line.trim();
        if let Some(value) = line.strip_prefix("description:") {
            let value = single_line(strip_quotes(value.trim()));
            if !value.is_empty() {
                return value;
            }
        }
        if fallback.is_none()
            && !trimmed.is_empty()
            && trimmed != "---"
            && !line.starts_with("name:")
            && !line.starts_with("description:")
        {
            let text = trimmed.trim_start_matches('#').trim();
            if !text.is_empty() {
                fallback = Some(single_line(text));
            }
        }
    }
    fallback.unwrap_or_default()
}

fn validate_skill_name(name: &str) -> AppResult<()> {
    let valid = !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        && name != "."
        && name != "..";
    if valid {
        Ok(())
    } else {
        Err(AppError::validation("技能名称非法"))
    }
}

async fn is_existing_dir(path: &Path) -> bool {
    tokio::fs::metadata(path)
        .await
        .map(|metadata| metadata.is_dir())
        .unwrap_or(false)
}

/// 只收 `.agents/skills` 的直接子目录；跳过隐藏、非目录、符号链接与不可读项。
async fn discover_skills(skills_dir: &Path) -> Vec<SkillSummary> {
    let mut skills = Vec::new();
    let Ok(mut entries) = tokio::fs::read_dir(skills_dir).await else {
        return skills;
    };
    loop {
        let entry = match entries.next_entry().await {
            Ok(Some(entry)) => entry,
            _ => break,
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.is_empty() || name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type().await else {
            continue;
        };
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }

        let skill_path: PathBuf = entry.path().join(SKILL_FILE);
        let Ok(metadata) = tokio::fs::symlink_metadata(&skill_path).await else {
            continue;
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            continue;
        }
        // 列表与读取共用同一上限：超大文件不进入索引，避免扫描时整体读入。
        if metadata.len() > MAX_SKILL_BYTES {
            continue;
        }
        let Ok(content) = tokio::fs::read_to_string(&skill_path).await else {
            continue;
        };
        if content.is_empty() {
            continue;
        }
        let Ok(canonical) = tokio::fs::canonicalize(&skill_path).await else {
            continue;
        };
        skills.push(SkillSummary {
            name,
            description: parse_skill_description(&content),
            path: canonical.to_string_lossy().into_owned(),
            chars: content.chars().count(),
        });
    }
    skills
}

/// 去掉成对单双引号；不配对时原样返回。
fn strip_quotes(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

/// 连续空白压成单个空格，并按字符数截断到描述上限。
fn single_line(text: &str) -> String {
    let mut flattened = String::new();
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = !flattened.is_empty();
        } else {
            if pending_space {
                flattened.push(' ');
                pending_space = false;
            }
            flattened.push(ch);
        }
    }
    flattened.chars().take(MAX_DESCRIPTION_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(name: &str, description: &str, path: &str, chars: usize) -> SkillSummary {
        SkillSummary {
            name: name.to_string(),
            description: description.to_string(),
            path: path.to_string(),
            chars,
        }
    }

    #[test]
    fn parses_quoted_frontmatter_description() {
        let content = "---\nname: alpha-real\ndescription: \"Quoted desc\"\n---\n# Alpha\n";
        assert_eq!(parse_skill_description(content), "Quoted desc");

        let content = "---\ndescription: 'Single quoted'\n---\n";
        assert_eq!(parse_skill_description(content), "Single quoted");
    }

    #[test]
    fn falls_back_to_first_heading_or_text_line() {
        assert_eq!(
            parse_skill_description("---\nname: alpha\n---\n# Alpha Skill\n\nBody\n"),
            "Alpha Skill"
        );
        assert_eq!(
            parse_skill_description("---\nname: alpha\n---\nPlain line\n"),
            "Plain line"
        );
        assert_eq!(parse_skill_description("---\nname: alpha\n---\n"), "");
    }

    #[test]
    fn truncates_description_to_two_hundred_chars() {
        let description = "x".repeat(250);
        let parsed = parse_skill_description(&format!("description: {description}\n"));
        assert_eq!(parsed, "x".repeat(200));
        assert_eq!(parsed.chars().count(), 200);
    }

    #[test]
    fn flattens_whitespace_in_description() {
        assert_eq!(
            parse_skill_description("#   Many\t spaces\n"),
            "Many spaces"
        );
    }

    #[test]
    fn renders_skill_index_with_exact_format_and_chars() {
        let skills = vec![
            summary("alpha", "First", "/tmp/alpha/SKILL.md", 3),
            summary("beta", "Second", "/tmp/beta/SKILL.md", 4),
        ];
        let rendered = render_skill_index(&skills);
        assert_eq!(
            rendered,
            "- alpha: First (/tmp/alpha/SKILL.md)\n- beta: Second (/tmp/beta/SKILL.md)\n"
        );
        assert_eq!(rendered.chars().count(), 73);
    }

    #[test]
    fn formats_skill_index_section_with_header_and_no_trailing_newline() {
        let skills = vec![
            summary("alpha", "First", "/tmp/alpha/SKILL.md", 3),
            summary("beta", "Second", "/tmp/beta/SKILL.md", 4),
        ];
        let section = format_skill_index_section(&skills);
        assert_eq!(
            section,
            format!(
                "{SKILL_INDEX_HEADER}\n- alpha: First (/tmp/alpha/SKILL.md)\n- beta: Second (/tmp/beta/SKILL.md)"
            )
        );
        assert!(!section.ends_with('\n'));
    }

    #[test]
    fn empty_skill_index_section_is_empty_string() {
        assert_eq!(format_skill_index_section(&[]), "");
    }

    #[test]
    fn normalize_skill_binding_trims_and_dedups_in_order() {
        let names = vec![
            " alpha ".to_string(),
            "beta".to_string(),
            "alpha".to_string(),
            "a.b_c-d".to_string(),
        ];
        assert_eq!(
            normalize_skill_binding(&names).unwrap(),
            vec!["alpha", "beta", "a.b_c-d"]
        );
        assert_eq!(normalize_skill_binding(&[]).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn normalize_skill_binding_rejects_empty_and_illegal_names() {
        let empty = normalize_skill_binding(&["  ".to_string()]).unwrap_err();
        assert_eq!(empty.code.as_str(), "VALIDATION_FAILED");
        assert_eq!(empty.message, "技能名称不能为空");

        for raw in ["a/b", "a b", "../escape", "技能", &"x".repeat(129)] {
            let error = normalize_skill_binding(&[raw.to_string()]).unwrap_err();
            assert_eq!(error.code.as_str(), "VALIDATION_FAILED");
            assert_eq!(error.message, format!("技能名称非法：{raw}"));
        }
    }

    #[test]
    fn normalize_skill_binding_caps_after_dedup_at_twenty() {
        let names: Vec<String> = (0..21).map(|index| format!("skill-{index}")).collect();
        let error = normalize_skill_binding(&names).unwrap_err();
        assert_eq!(error.code.as_str(), "VALIDATION_FAILED");
        assert_eq!(error.message, "最多绑定 20 个技能");

        // 重复项先去重，去重后不超过 20 项时仍可接受。
        let repeated: Vec<String> = (0..21).map(|_| "alpha".to_string()).collect();
        assert_eq!(
            normalize_skill_binding(&repeated).unwrap(),
            vec!["alpha"]
        );
    }
}
