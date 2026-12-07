//! 房间业务规则。
//!
//! 关键不变量：工作空间目录必须真实存在且是目录；每个房间自动包含内置主持人，
//! 且主持人固定为内置主持人；客户端不能手动指定或更换主持人。
//! 三条都在服务层强制，路由层不做业务判断。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use crate::domain::room::{
    ArchivedFilter, CreateRoomInput, ReadState, Room, RoomNoMentionMode, RoomOverview,
    RoomPermissionMode, RoomStatus, RoomType, UpdateRoomInput, DEFAULT_ROOM_DISCUSSION_ROUNDS,
    DEFAULT_ROOM_NO_MENTION_MODE, DEFAULT_ROOM_PERMISSION_MODE, MAX_ROOM_DISCUSSION_ROUNDS,
    MIN_ROOM_DISCUSSION_ROUNDS,
};
use crate::domain::run::RunStatus;
use crate::error::{AppError, AppResult};
use crate::services::builtin_moderator::BuiltinModeratorService;
use crate::services::sessions::SessionService;
use crate::services::{
    as_positive_id, parse_id, require_body, require_non_empty_string,
};
use crate::store::interactions::RoomInteractionCounts;
use crate::store::read_state::{ReadStateRow, READ_STATE_PRINCIPAL};
use crate::store::{
    AgentStore, InteractionStore, MessageStore, ReadStateStore, RoomStore, RunStore,
};

/// 直聊沙盒目录名：`{storage_root}/direct-workspaces/direct-{agent_id}`。
const DIRECT_WORKSPACES_DIR: &str = "direct-workspaces";

pub struct RoomService {
    rooms: RoomStore,
    messages: MessageStore,
    read_state: ReadStateStore,
    runs: RunStore,
    interactions: InteractionStore,
    agents: AgentStore,
    builtin_moderator: BuiltinModeratorService,
    sessions: Arc<SessionService>,
    storage_root: PathBuf,
}

impl RoomService {
    pub fn new(
        rooms: RoomStore,
        messages: MessageStore,
        read_state: ReadStateStore,
        runs: RunStore,
        interactions: InteractionStore,
        agents: AgentStore,
        builtin_moderator: BuiltinModeratorService,
        sessions: Arc<SessionService>,
        storage_root: impl Into<PathBuf>,
    ) -> Self {
        Self {
            rooms,
            messages,
            read_state,
            runs,
            interactions,
            agents,
            builtin_moderator,
            sessions,
            storage_root: storage_root.into(),
        }
    }

    /// 普通房间列表；直聊通过 `list_direct` 单独获取。
    pub async fn list(&self) -> AppResult<Vec<Room>> {
        self.rooms.list_by_kind(RoomType::Group).await
    }

    /// 直聊房间列表（侧栏「对话」分组）。
    pub async fn list_direct(&self) -> AppResult<Vec<Room>> {
        self.rooms.list_by_kind(RoomType::Direct).await
    }

    /// 按归档过滤的列表；`Active` 是默认语义。
    pub async fn list_filtered(
        &self,
        room_type: RoomType,
        archived: ArchivedFilter,
    ) -> AppResult<Vec<Room>> {
        self.rooms.list_by_kind_filtered(room_type, archived).await
    }

    /// 按 id 读取房间；归档房间同样可读。
    pub async fn get(&self, raw_room_id: &str) -> AppResult<Room> {
        let room_id = parse_id(raw_room_id)?;
        self.require_room(room_id).await
    }

    /// 单房间读位与未读数；没有读位时从 0 起算。
    pub async fn read_state(&self, raw_room_id: &str) -> AppResult<ReadState> {
        let room_id = parse_id(raw_room_id)?;
        self.require_room(room_id).await?;
        let row = self.read_state.get(room_id, READ_STATE_PRINCIPAL).await?;
        let (last_read_seq, last_read_message_id) = row
            .as_ref()
            .map(|row| (row.last_read_seq, row.last_read_message_id))
            .unwrap_or((0, 0));
        let unread_count = self
            .read_state
            .unread_count(room_id, last_read_message_id)
            .await?;
        Ok(ReadState {
            last_read_seq,
            last_read_message_id,
            unread_count,
        })
    }

    /// 推进读位：只接受本房间主线消息，seq 由服务端回填，只前进不回退。
    pub async fn mark_read_state(
        &self,
        raw_room_id: &str,
        last_read_message_id: i64,
    ) -> AppResult<ReadState> {
        let room_id = parse_id(raw_room_id)?;
        self.require_room(room_id).await?;
        let message = self
            .messages
            .get_by_id(last_read_message_id)
            .await?
            .ok_or_else(|| AppError::validation("消息不存在"))?;
        if message.room_id != room_id {
            return Err(AppError::validation("消息不属于该房间"));
        }
        if message.thread_root_id.is_some() {
            return Err(AppError::validation("线程回复不能作为读位"));
        }
        let row = self
            .read_state
            .advance(
                room_id,
                READ_STATE_PRINCIPAL,
                message.id,
                message.seq,
            )
            .await?;
        let unread_count = self
            .read_state
            .unread_count(room_id, row.last_read_message_id)
            .await?;
        Ok(ReadState {
            last_read_seq: row.last_read_seq,
            last_read_message_id: row.last_read_message_id,
            unread_count,
        })
    }

    /// 房间概览：状态只由服务端数据按五档优先级判定。
    pub async fn overview(&self, room_type: RoomType) -> AppResult<Vec<RoomOverview>> {
        let rooms = self.rooms.list_by_kind(room_type).await?;
        let read_by_room: HashMap<i64, ReadStateRow> = self
            .read_state
            .list(READ_STATE_PRINCIPAL)
            .await?
            .into_iter()
            .map(|row| (row.room_id, row))
            .collect();
        let unread_by_room = self.read_state.unread_counts(READ_STATE_PRINCIPAL).await?;
        let failed_rooms = self.read_state.failed_rooms(READ_STATE_PRINCIPAL).await?;
        let running_rooms: HashSet<i64> = self
            .runs
            .list_by_status(RunStatus::Running)
            .await?
            .into_iter()
            .map(|run| run.room_id)
            .collect();
        let interaction_counts: HashMap<i64, RoomInteractionCounts> = self
            .interactions
            .counts_by_room()
            .await?
            .into_iter()
            .map(|counts| (counts.room_id, counts))
            .collect();

        Ok(rooms
            .into_iter()
            .map(|room| {
                let room_id = room.id;
                let unread_count = unread_by_room.get(&room_id).copied().unwrap_or(0);
                let counts = interaction_counts.get(&room_id);
                let pending_interaction_count = counts.map(|value| value.pending).unwrap_or(0);
                let orphaned_interaction_count = counts.map(|value| value.orphaned).unwrap_or(0);
                let status = if pending_interaction_count > 0 || orphaned_interaction_count > 0 {
                    RoomStatus::NeedsYou
                } else if failed_rooms.contains(&room_id) {
                    RoomStatus::Failed
                } else if running_rooms.contains(&room_id) {
                    RoomStatus::Running
                } else if unread_count > 0 {
                    RoomStatus::Unread
                } else {
                    RoomStatus::Idle
                };
                RoomOverview {
                    room,
                    status,
                    unread_count,
                    pending_interaction_count,
                    orphaned_interaction_count,
                    last_read_seq: read_by_room
                        .get(&room_id)
                        .map(|row| row.last_read_seq)
                        .unwrap_or(0),
                }
            })
            .collect())
    }

    pub async fn create(&self, input: Value) -> AppResult<Room> {
        let body = require_body(input)?;
        // 直聊只能经专用端点创建（自动沙盒与幂等规则在 ensure_direct_chat）。
        if let Some(raw_type) = body.get("roomType") {
            let room_type = RoomType::parse(
                raw_type
                    .as_str()
                    .ok_or_else(|| AppError::validation("roomType 必须是字符串"))?,
            )?;
            if room_type != RoomType::Group {
                return Err(AppError::validation(
                    "直聊房间请使用智能体的直聊入口创建",
                ));
            }
        }
        let name = require_non_empty_string(body.get("name"), "name")?;
        let (workspace_dir, workspace_dirs) =
            require_workspace_dirs(body.get("workspaceDirs"), body.get("workspaceDir")).await?;
        let member_ids = parse_member_ids(body.get("memberIds"))?;
        let no_mention_mode = parse_no_mention_mode(&body)?;
        let discussion_max_rounds = match body.get("discussionMaxRounds") {
            None => DEFAULT_ROOM_DISCUSSION_ROUNDS,
            Some(value) => parse_discussion_max_rounds(value)?,
        };
        let permission_mode = match body.get("permissionMode") {
            None => DEFAULT_ROOM_PERMISSION_MODE,
            Some(value) => parse_permission_mode(value)?,
        };

        // 主持人由系统固定，不接受客户端手动指定。
        if body.contains_key("moderatorAgentId")
            && parse_moderator_id(body.get("moderatorAgentId"))?.is_some()
        {
            return Err(AppError::validation("主持人由系统内置，不支持手动指定"));
        }

        let moderator = self.builtin_moderator.ensure().await?;
        let mut members = member_ids;
        members.push(moderator.id);
        members.sort_unstable();
        members.dedup();

        for agent_id in &members {
            if *agent_id != moderator.id {
                self.require_agent(*agent_id).await?;
            }
        }

        self.rooms
            .create(CreateRoomInput {
                name,
                workspace_dir,
                workspace_dirs,
                moderator_agent_id: Some(moderator.id),
                member_ids: members,
                no_mention_mode,
                discussion_max_rounds,
                permission_mode,
                room_type: RoomType::Group,
            })
            .await
    }

    /// 直聊房间的只读查询；未创建时返回 `None`。
    pub async fn get_direct_chat(&self, raw_agent_id: &str) -> AppResult<Option<Room>> {
        let agent_id = parse_id(raw_agent_id)?;
        self.require_agent(agent_id).await?;
        self.rooms.get_direct_for_agent(agent_id).await
    }

    /// 幂等创建直聊房间：已存在时直接返回；新建时自动分配独立沙盒工作区。
    ///
    /// 房间名即展示名（`与 {agent.name} 对话`），会话总览等按房间名显示
    /// 的地方无需区分；直聊不带主持人、固定 mentions 回复模式与 auto 权限。
    pub async fn ensure_direct_chat(&self, raw_agent_id: &str) -> AppResult<(Room, bool)> {
        let agent_id = parse_id(raw_agent_id)?;
        let Some(agent) = self.agents.get_by_id(agent_id).await? else {
            return Err(AppError::not_found(format!(
                "智能体不存在：{agent_id}"
            )));
        };
        if let Some(existing) = self.rooms.get_direct_for_agent(agent_id).await? {
            return Ok((existing, false));
        }

        let workspace = self
            .storage_root
            .join(DIRECT_WORKSPACES_DIR)
            .join(format!("direct-{agent_id}"));
        let workspace_dir = workspace.to_string_lossy().into_owned();
        if let Err(error) = std::fs::create_dir_all(&workspace) {
            return Err(AppError::with_source(
                crate::error::ErrorCode::InternalError,
                format!("无法创建直聊工作区：{}", workspace.display()),
                error,
            ));
        }

        let created = self
            .rooms
            .create_direct_if_absent(
                agent_id,
                CreateRoomInput {
                    name: format!("与 {} 对话", agent.name),
                    workspace_dir: workspace_dir.clone(),
                    workspace_dirs: vec![workspace_dir],
                    moderator_agent_id: None,
                    member_ids: vec![agent_id],
                    no_mention_mode: RoomNoMentionMode::Mentioned,
                    discussion_max_rounds: 1,
                    permission_mode: DEFAULT_ROOM_PERMISSION_MODE,
                    room_type: RoomType::Direct,
                },
            )
            .await;
        match created {
            Ok(room) => Ok(room),
            Err(error) => {
                // 并发请求共享同一沙盒路径；只有确认直聊仍不存在时才回收目录，
                // 避免失败方删掉已成功创建的房间工作区。
                let succeeded = matches!(
                    self.rooms.get_direct_for_agent(agent_id).await,
                    Ok(Some(_))
                );
                if !succeeded {
                    let _ = std::fs::remove_dir_all(&workspace);
                }
                Err(error)
            }
        }
    }

    /// 示例房间：按名复用活跃群房间，不存在时在数据目录下建沙盒并加入全部成员。
    ///
    /// 示例房间是普通群房间，删除、归档与改名都走既有房间链路；这里不做
    /// 常驻种子，也不记录隐藏标记。
    pub async fn ensure_sample_room(&self) -> AppResult<Room> {
        const SAMPLE_ROOM_NAME: &str = "示例房间";

        if let Some(existing) = self
            .rooms
            .find_active_group_by_name(SAMPLE_ROOM_NAME)
            .await?
        {
            return Ok(existing);
        }

        let workspace = self.storage_root.join("onboarding").join("sample-room");
        if let Err(error) = std::fs::create_dir_all(&workspace) {
            return Err(AppError::with_source(
                crate::error::ErrorCode::InternalError,
                format!("无法创建示例房间工作区：{}", workspace.display()),
                error,
            ));
        }
        let workspace_dir = workspace.to_string_lossy().into_owned();
        let moderator = self.builtin_moderator.ensure().await?;
        let mut members: Vec<i64> = self
            .agents
            .list()
            .await?
            .into_iter()
            .filter(|agent| agent.builtin_role.is_none())
            .map(|agent| agent.id)
            .collect();
        members.push(moderator.id);
        members.sort_unstable();
        members.dedup();

        self.rooms
            .create(CreateRoomInput {
                name: SAMPLE_ROOM_NAME.to_string(),
                workspace_dir: workspace_dir.clone(),
                workspace_dirs: vec![workspace_dir],
                moderator_agent_id: Some(moderator.id),
                member_ids: members,
                no_mention_mode: DEFAULT_ROOM_NO_MENTION_MODE,
                discussion_max_rounds: DEFAULT_ROOM_DISCUSSION_ROUNDS,
                permission_mode: DEFAULT_ROOM_PERMISSION_MODE,
                room_type: RoomType::Group,
            })
            .await
    }

    pub async fn update(&self, raw_id: &str, input: Value) -> AppResult<Room> {
        let id = parse_id(raw_id)?;
        let room = self.require_room(id).await?;
        let body = require_body(input)?;
        let mut patch = UpdateRoomInput::default();
        let direct = room.room_type == RoomType::Direct;

        if body.contains_key("moderatorAgentId") {
            return Err(AppError::validation("主持人由系统内置，不支持修改"));
        }
        // 直聊的单成员与展示名由系统维护；只开放权限与工作目录，
        // 避免通用 PATCH 把主持人/回复模式等房间语义写进直聊。
        if direct {
            let illegal: Vec<&String> = body
                .keys()
                .filter(|key| {
                    !matches!(
                        key.as_str(),
                        "permissionMode" | "workspaceDir" | "workspaceDirs"
                    )
                })
                .collect();
            if !illegal.is_empty() {
                return Err(AppError::constraint(
                    "直聊房间只支持调整权限模式与工作目录",
                ));
            }
        }
        if let Some(value) = body.get("name") {
            patch.name = Some(require_non_empty_string(Some(value), "name")?);
        }
        if body.contains_key("workspaceDirs") {
            let (_, dirs) =
                require_workspace_dirs(body.get("workspaceDirs"), None).await?;
            patch.workspace_dirs = Some(dirs);
        } else if let Some(value) = body.get("workspaceDir") {
            patch.workspace_dir = Some(require_workspace_dir(Some(value)).await?);
        }
        if body.contains_key("noMentionMode") || body.contains_key("replyMode") {
            patch.no_mention_mode = Some(parse_no_mention_mode(&body)?);
        }
        if let Some(value) = body.get("discussionMaxRounds") {
            patch.discussion_max_rounds = Some(parse_discussion_max_rounds(value)?);
        }
        if let Some(value) = body.get("permissionMode") {
            patch.permission_mode = Some(parse_permission_mode(value)?);
        }

        // 修复历史房间：确保内置主持人仍是成员并担任主持人；直聊无主持人，
        // 不能走这条回填，否则会破坏「单成员、无主持人」不变量。
        if !direct {
            let moderator = self.builtin_moderator.ensure().await?;
            self.rooms.add_member(id, moderator.id).await?;
            patch.moderator_agent_id = Some(Some(moderator.id));
        }

        self.rooms
            .update(id, patch)
            .await?
            .ok_or_else(|| AppError::not_found(format!("房间不存在：{id}")))
    }

    /// 删除房间及其全部房间级数据。
    ///
    /// 运行中的讨论、委派批次或智能体回复仍在后台循环，直接删除会与消息写入
    /// 竞争，因此先拒绝并要求停止。
    /// 归档房间：只收起，不删历史；重复调用幂等。
    pub async fn archive(&self, raw_room_id: &str) -> AppResult<Room> {
        self.set_archived(raw_room_id, true).await
    }

    /// 恢复归档房间；重复调用幂等。
    pub async fn restore(&self, raw_room_id: &str) -> AppResult<Room> {
        self.set_archived(raw_room_id, false).await
    }

    async fn set_archived(&self, raw_room_id: &str, archived: bool) -> AppResult<Room> {
        let room_id = parse_id(raw_room_id)?;
        self.rooms
            .set_archived(room_id, archived)
            .await?
            .ok_or_else(|| AppError::not_found(format!("房间不存在：{room_id}")))
    }

    pub async fn remove(&self, raw_id: &str) -> AppResult<()> {
        let id = parse_id(raw_id)?;
        self.require_room(id).await?;

        if self.rooms.has_running_discussion(id).await? {
            return Err(AppError::constraint("房间有进行中的讨论，请先停止讨论"));
        }
        if self.rooms.has_running_collaboration(id).await? {
            return Err(AppError::constraint("房间有进行中的委派，请先停止委派"));
        }
        if self.rooms.has_running_runs(id).await? {
            return Err(AppError::constraint(
                "房间有运行中的回复，请等待完成或停止后再删除",
            ));
        }

        if self.rooms.delete(id).await? {
            // 会话记录已随事务删除；存储目录按房间整体清理，失败只留下临时目录。
            self.sessions.delete_room_storage(id);
        }
        Ok(())
    }

    pub async fn add_member(&self, raw_room_id: &str, raw_agent_id: &str) -> AppResult<Room> {
        let room = self.require_room(parse_id(raw_room_id)?).await?;
        if room.room_type == RoomType::Direct {
            return Err(AppError::constraint("直聊房间不支持添加成员"));
        }
        let agent_id = parse_id(raw_agent_id)?;
        self.require_agent(agent_id).await?;

        self.rooms.add_member(room.id, agent_id).await?;
        self.require_room(room.id).await
    }

    pub async fn remove_member(
        &self,
        raw_room_id: &str,
        raw_agent_id: &str,
    ) -> AppResult<Room> {
        let room = self.require_room(parse_id(raw_room_id)?).await?;
        if room.room_type == RoomType::Direct {
            return Err(AppError::constraint(
                "直聊房间不支持移除成员；删除智能体即可清理直聊",
            ));
        }
        let agent_id = parse_id(raw_agent_id)?;
        let agent = self.agents.get_by_id(agent_id).await?;

        if agent
            .as_ref()
            .is_some_and(|item| item.builtin_role.is_some())
        {
            return Err(AppError::constraint("内置主持人不能移出房间"));
        }
        if room.moderator_agent_id == Some(agent_id) {
            return Err(AppError::constraint(
                "该成员是房间主持人，请先更换主持人",
            ));
        }

        if !self.rooms.remove_member(room.id, agent_id).await? {
            return Err(AppError::not_found(format!(
                "房间成员不存在：{agent_id}"
            )));
        }

        // 成员关系已删除；归档其活动会话，避免重新加入后继续续接旧上下文。
        // 归档失败不阻塞移除，结构化日志便于排查。
        if let Err(error) = self.sessions.archive_by_agent(room.id, agent_id).await {
            tracing::error!(
                room_id = room.id,
                agent_id,
                error = %error,
                "agent_session_archive_failed"
            );
        }

        self.require_room(room.id).await
    }

    async fn require_room(&self, id: i64) -> AppResult<Room> {
        self.rooms
            .get_by_id(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("房间不存在：{id}")))
    }

    async fn require_agent(&self, agent_id: i64) -> AppResult<()> {
        if self.agents.get_by_id(agent_id).await?.is_none() {
            return Err(AppError::not_found(format!(
                "智能体不存在：{agent_id}"
            )));
        }
        Ok(())
    }
}

fn parse_member_ids(value: Option<&Value>) -> AppResult<Vec<i64>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Value::Array(items) = value else {
        return Err(AppError::validation("memberIds 必须是智能体 id 数组"));
    };
    let mut ids = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = as_positive_id(item) else {
            return Err(AppError::validation("memberIds 必须是智能体 id 数组"));
        };
        ids.push(id);
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

fn parse_moderator_id(value: Option<&Value>) -> AppResult<Option<i64>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => as_positive_id(value)
            .map(Some)
            .ok_or_else(|| {
                AppError::validation("moderatorAgentId 必须是智能体 id 或 null")
            }),
    }
}

fn parse_discussion_max_rounds(value: &Value) -> AppResult<i64> {
    match as_positive_id(value) {
        Some(rounds)
            if (MIN_ROOM_DISCUSSION_ROUNDS..=MAX_ROOM_DISCUSSION_ROUNDS)
                .contains(&rounds) =>
        {
            Ok(rounds)
        }
        _ => Err(AppError::validation(format!(
            "discussionMaxRounds 必须是 {MIN_ROOM_DISCUSSION_ROUNDS}..{MAX_ROOM_DISCUSSION_ROUNDS} 的整数"
        ))),
    }
}

/// 解析无 @ 模式：优先 `noMentionMode`，兼容旧键 `replyMode`（mentions→mentioned）。
fn parse_no_mention_mode(
    body: &serde_json::Map<String, Value>,
) -> AppResult<RoomNoMentionMode> {
    let value = body
        .get("noMentionMode")
        .or_else(|| body.get("replyMode"));
    let Some(value) = value else {
        return Ok(DEFAULT_ROOM_NO_MENTION_MODE);
    };
    value
        .as_str()
        .ok_or_else(|| {
            AppError::validation(format!(
                "noMentionMode 必须是 {} 之一",
                RoomNoMentionMode::ALL.map(RoomNoMentionMode::as_str).join(" | ")
            ))
        })
        .and_then(RoomNoMentionMode::parse)
}

fn parse_permission_mode(value: &Value) -> AppResult<RoomPermissionMode> {
    value
        .as_str()
        .ok_or_else(|| {
            AppError::validation(format!(
                "permissionMode 必须是 {} 之一",
                RoomPermissionMode::ALL
                    .map(RoomPermissionMode::as_str)
                    .join(" | ")
            ))
        })
        .and_then(RoomPermissionMode::parse)
}

/// 解析 1–32 个已存在目录；第一个作为运行 cwd。
async fn require_workspace_dirs(
    dirs_value: Option<&Value>,
    single_value: Option<&Value>,
) -> AppResult<(String, Vec<String>)> {
    let mut raw_dirs = Vec::new();
    if let Some(value) = dirs_value {
        let items = value
            .as_array()
            .ok_or_else(|| AppError::validation("workspaceDirs 必须是字符串数组"))?;
        if items.is_empty() {
            return Err(AppError::validation("workspaceDirs 至少需要一个目录"));
        }
        for item in items {
            let dir = item
                .as_str()
                .map(str::trim)
                .filter(|dir| !dir.is_empty())
                .ok_or_else(|| {
                    AppError::validation("workspaceDirs 每项必须是非空字符串")
                })?;
            raw_dirs.push(dir.to_string());
        }
    } else if let Some(value) = single_value {
        raw_dirs.push(require_non_empty_string(Some(value), "workspaceDir")?);
    } else {
        return Err(AppError::validation(
            "缺少 workspaceDirs 或 workspaceDir",
        ));
    }

    let mut dirs: Vec<String> = Vec::new();
    for dir in raw_dirs {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    if dirs.len() > 32 {
        return Err(AppError::validation("workspaceDirs 最多 32 个目录"));
    }

    for dir in &dirs {
        match tokio::fs::metadata(dir).await {
            Err(_) => {
                return Err(AppError::validation(format!(
                    "工作空间目录不存在：{dir}"
                )))
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(AppError::validation(format!(
                    "工作空间路径不是目录：{dir}"
                )))
            }
            Ok(_) => {}
        }
    }

    let primary = dirs[0].clone();
    Ok((primary, dirs))
}

/// 显式判定存在性与目录类型，错误统一转成 400。
pub(crate) async fn require_workspace_dir(value: Option<&Value>) -> AppResult<String> {
    let dir = require_non_empty_string(value, "workspaceDir")?;
    require_workspace_dir_value(&dir).await
}

/// 已去空的目录路径校验；供需要先 trim 的调用方复用。
pub(crate) async fn require_workspace_dir_value(dir: &str) -> AppResult<String> {
    match tokio::fs::metadata(dir).await {
        Err(_) => Err(AppError::validation(format!(
            "工作空间目录不存在：{dir}"
        ))),
        Ok(metadata) if !metadata.is_dir() => Err(AppError::validation(format!(
            "工作空间路径不是目录：{dir}"
        ))),
        Ok(_) => Ok(dir.to_string()),
    }
}
