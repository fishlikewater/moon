//! 收件箱：把交互、运行与未读合成为四分区待办。
//!
//! 来源口径与 `ROADMAP` A.7/B.3 的 v1 范围一致：待处理/无主交互、失败
//! 运行、进行中运行、完成未读。`inbox_state` 只覆盖展示分区，不改变源
//! 状态；前端不重复计算分区。

use std::collections::HashMap;

use crate::domain::agent::Agent;
use crate::domain::inbox::{
    InboxCounts, InboxItem, InboxReason, InboxResponse, InboxSection, SnoozeUntil,
};
use crate::domain::interaction::InteractionStatus;
use crate::domain::now_ms;
use crate::domain::room::Room;
use crate::domain::run::{AgentRun, RunStatus};
use crate::domain::source::IntakeCandidate;
use crate::domain::task::{Task, TaskStatus};
use crate::domain::workflow::{WorkflowRun, WorkflowRunStatus};
use crate::error::{AppError, AppResult};
use crate::store::inbox_state::{InboxStateRow, INBOX_STATUS_DONE, INBOX_STATUS_SNOOZED};
use crate::store::interactions::InteractionInboxRow;
use crate::store::read_state::READ_STATE_PRINCIPAL;
use crate::store::{
    AgentStore, CollaborationStore, InboxStateStore, InteractionStore, ReadStateStore, RoomStore, RunStore, SourceStore,
    TaskStore, WorkflowStore,
};

/// 已处理区保留的未答终态交互数量。
const TERMINAL_INTERACTION_LIMIT: i64 = 50;
/// 失败运行最多保留的条数；避免历史失败淹没收件箱。
const FAILED_RUN_LIMIT: usize = 50;
/// 暂停/失败工作流最多保留的条数。
const WORKFLOW_RUN_LIMIT: i64 = 50;
/// 待处理来源候选最多保留的条数。
const CANDIDATE_LIMIT: i64 = 50;

pub struct InboxService {
    collaborations: CollaborationStore,
    rooms: RoomStore,
    agents: AgentStore,
    interactions: InteractionStore,
    runs: RunStore,
    tasks: TaskStore,
    workflows: WorkflowStore,
    sources: SourceStore,
    read_state: ReadStateStore,
    inbox_state: InboxStateStore,
}

impl InboxService {
    pub fn new(
        collaborations: CollaborationStore,
        rooms: RoomStore,
        agents: AgentStore,
        interactions: InteractionStore,
        runs: RunStore,
        tasks: TaskStore,
        workflows: WorkflowStore,
        sources: SourceStore,
        read_state: ReadStateStore,
        inbox_state: InboxStateStore,
    ) -> Self {
        Self {
            collaborations,
            rooms,
            agents,
            interactions,
            runs,
            tasks,
            workflows,
            sources,
            read_state,
            inbox_state,
        }
    }

    /// 派生完整收件箱；分区、排序与计数都在这里完成。
    pub async fn list(&self) -> AppResult<InboxResponse> {
        let now = now_ms();
        let rooms = self.rooms.list().await?;
        let agents = self.agents.list().await?;
        // 归档房间不产新收件箱项；恢复后重新参与派生。
        let room_by_id: HashMap<i64, &Room> = rooms
            .iter()
            .filter(|room| room.archived_at.is_none())
            .map(|room| (room.id, room))
            .collect();
        let agent_by_id: HashMap<i64, &Agent> =
            agents.iter().map(|agent| (agent.id, agent)).collect();

        let open = self.interactions.list_open().await?;
        let terminal = self
            .interactions
            .list_terminal_recent(TERMINAL_INTERACTION_LIMIT)
            .await?;
        let running = self.runs.list_by_status(RunStatus::Running).await?;
        let mut failed = self.runs.list_by_status(RunStatus::Failed).await?;
        failed.sort_by(|left, right| {
            right
                .finished_at
                .unwrap_or(right.created_at)
                .cmp(&left.finished_at.unwrap_or(left.created_at))
                .then_with(|| right.id.cmp(&left.id))
        });
        failed.truncate(FAILED_RUN_LIMIT);
        let unread_by_room = self.read_state.unread_counts(READ_STATE_PRINCIPAL).await?;
        let review_tasks = self.tasks.list_by_status(TaskStatus::Review).await?;
        let blocked_tasks = self.tasks.list_by_status(TaskStatus::Blocked).await?;
        let workflow_runs = self.workflows.list_attention(WORKFLOW_RUN_LIMIT).await?;
        let states: HashMap<String, InboxStateRow> = self
            .inbox_state
            .list_all()
            .await?
            .into_iter()
            .map(|row| (row.item_key.clone(), row))
            .collect();

        let mut items = Vec::new();
        for row in &open {
            if let Some(room) = room_by_id.get(&row.room_id).copied() {
                items.push(interaction_item(
                    row,
                    room,
                    agent_by_id.get(&row.agent_id.unwrap_or_default()).copied(),
                    InboxSection::NeedsYou,
                ));
            }
        }
        for row in &terminal {
            if let Some(room) = room_by_id.get(&row.room_id).copied() {
                items.push(interaction_item(
                    row,
                    room,
                    agent_by_id.get(&row.agent_id.unwrap_or_default()).copied(),
                    InboxSection::Done,
                ));
            }
        }
        for run in &running {
            if let Some(room) = room_by_id.get(&run.room_id).copied() {
                items.push(run_item(
                    run,
                    room,
                    agent_by_id.get(&run.agent_id).copied(),
                    InboxReason::Running,
                    InboxSection::Running,
                ));
            }
        }
        for run in &failed {
            if let Some(room) = room_by_id.get(&run.room_id).copied() {
                items.push(run_item(
                    run,
                    room,
                    agent_by_id.get(&run.agent_id).copied(),
                    InboxReason::Failed,
                    InboxSection::NeedsYou,
                ));
            }
        }
        for (id, room_id, moderator_id, round, updated_at) in self.collaborations.waiting_reviews().await? {
            let Some(room) = room_by_id.get(&room_id) else {
                continue;
            };
            items.push(InboxItem {
                key: format!("collaboration:{id}:{round}:review"),
                room_id,
                room_name: room.name.clone(),
                agent_id: Some(moderator_id),
                agent_name: agent_by_id.get(&moderator_id).map(|agent| agent.name.clone()),
                reason: InboxReason::CollaborationReview,
                section: InboxSection::NeedsYou,
                created_at: updated_at,
                unread_count: 0,
                interaction_id: None,
                interaction_status: None,
                run_id: None,
                task_id: None,
                workflow_run_id: None,
                candidate_id: None,
                title: None,
                summary: None,
                snoozed_until: None,
            });
        }
        for task in review_tasks.iter().chain(blocked_tasks.iter()) {
            let Some(room) = room_by_id.get(&task.room_id).copied() else {
                continue;
            };
            let reason = if task.status == TaskStatus::Review {
                InboxReason::Review
            } else {
                InboxReason::Blocked
            };
            items.push(task_item(
                task,
                room,
                task.assignee_agent_id
                    .and_then(|agent_id| agent_by_id.get(&agent_id).copied()),
                reason,
            ));
        }
        for run in &workflow_runs {
            let Some(room) = room_by_id.get(&run.room_id).copied() else {
                continue;
            };
            let running = run.status == WorkflowRunStatus::Paused;
            if !running && run.status != WorkflowRunStatus::Failed {
                continue;
            }
            let waiting = if running {
                self.workflows.waiting_step_of(run.id).await?
            } else {
                None
            };
            let reason = if run.status == WorkflowRunStatus::Failed {
                InboxReason::Failed
            } else if waiting.is_some() {
                InboxReason::Question
            } else {
                InboxReason::Blocked
            };
            items.push(workflow_item(run, room, reason));
        }
        for candidate in self.sources.list_pending_candidates(CANDIDATE_LIMIT).await? {
            if let Some(room) = room_by_id.get(&candidate.room_id).copied() {
                items.push(candidate_item(&candidate, room));
            }
        }
        for (room_id, unread_count) in unread_by_room {
            if unread_count <= 0 {
                continue;
            }
            let Some(room) = room_by_id.get(&room_id).copied() else {
                continue;
            };
            items.push(InboxItem {
                key: format!("room:{room_id}:unread"),
                room_id,
                room_name: room.name.clone(),
                agent_id: None,
                agent_name: None,
                reason: InboxReason::Unread,
                section: InboxSection::NeedsYou,
                created_at: room.last_activity_at.unwrap_or(room.created_at),
                unread_count,
                interaction_id: None,
                interaction_status: None,
                run_id: None,
                task_id: None,
                workflow_run_id: None,
                candidate_id: None,
                title: None,
                summary: None,
                snoozed_until: None,
            });
        }

        let mut needs_you = Vec::new();
        let mut running_items = Vec::new();
        let mut snoozed_items = Vec::new();
        let mut done_items = Vec::new();
        for mut item in items {
            let key = item.key.clone();
            apply_state(&mut item, states.get(&key), now);
            match item.section {
                InboxSection::NeedsYou => needs_you.push(item),
                InboxSection::Running => running_items.push(item),
                InboxSection::Snoozed => snoozed_items.push(item),
                InboxSection::Done => done_items.push(item),
            }
        }

        needs_you.sort_by(|left, right| {
            needs_you_rank(left.reason)
                .cmp(&needs_you_rank(right.reason))
                .then_with(|| right.created_at.cmp(&left.created_at))
                .then_with(|| left.key.cmp(&right.key))
        });
        running_items.sort_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then_with(|| right.key.cmp(&left.key))
        });
        snoozed_items.sort_by(|left, right| {
            left.snoozed_until
                .unwrap_or(i64::MAX)
                .cmp(&right.snoozed_until.unwrap_or(i64::MAX))
                .then_with(|| left.created_at.cmp(&right.created_at))
                .then_with(|| left.key.cmp(&right.key))
        });
        done_items.sort_by(|left, right| {
            done_sort_at(right, &states)
                .cmp(&done_sort_at(left, &states))
                .then_with(|| right.key.cmp(&left.key))
        });

        let counts = InboxCounts {
            needs_you: needs_you.len() as i64,
            running: running_items.len() as i64,
            snoozed: snoozed_items.len() as i64,
            done: done_items.len() as i64,
        };
        let items = needs_you
            .into_iter()
            .chain(running_items)
            .chain(snoozed_items)
            .chain(done_items)
            .collect();
        Ok(InboxResponse { items, counts })
    }

    /// 侧栏轮询只需要计数；与 list 同一派生口径。
    pub async fn counts(&self) -> AppResult<InboxCounts> {
        Ok(self.list().await?.counts)
    }

    /// 标记完成：只写覆盖状态；审批/提问与进行中运行必须走各自入口。
    pub async fn mark_done(&self, item_key: &str) -> AppResult<InboxItem> {
        let item = self.find_item(item_key).await?;
        if item.reason == InboxReason::CollaborationReview {
            return Err(AppError::constraint("请在房间内处理分工复核"));
        }
        if item.reason == InboxReason::Running {
            return Err(AppError::constraint("进行中的运行不能标记完成"));
        }
        if matches!(
            item.interaction_status.as_deref(),
            Some("pending") | Some("orphaned")
        ) {
            return Err(AppError::constraint(
                "审批/提问请在房间内处理；无主交互请重新运行或放弃",
            ));
        }
        self.inbox_state.set_done(item_key).await?;
        Ok(item)
    }

    /// 稍后处理：到点前离开原分区；不改变源状态。
    pub async fn snooze(&self, item_key: &str, until: SnoozeUntil) -> AppResult<InboxItem> {
        let item = self.find_item(item_key).await?;
        if item.section == InboxSection::Done {
            return Err(AppError::constraint("已处理项不能稍后处理"));
        }
        self.inbox_state
            .set_snoozed(item_key, until.deadline(now_ms()))
            .await?;
        Ok(item)
    }

    async fn find_item(&self, item_key: &str) -> AppResult<InboxItem> {
        self.list()
            .await?
            .items
            .into_iter()
            .find(|item| item.key == item_key)
            .ok_or_else(|| AppError::not_found(format!("收件箱项不存在：{item_key}")))
    }
}

fn interaction_item(
    row: &InteractionInboxRow,
    room: &Room,
    agent: Option<&Agent>,
    section: InboxSection,
) -> InboxItem {
    InboxItem {
        key: format!("interaction:{}", row.id),
        room_id: room.id,
        room_name: room.name.clone(),
        agent_id: row.agent_id,
        agent_name: agent.map(|agent| agent.name.clone()),
        reason: if row.kind == "question" {
            InboxReason::Question
        } else {
            InboxReason::Approval
        },
        section,
        created_at: if section == InboxSection::Done {
            row.resolved_at.unwrap_or(row.created_at)
        } else {
            row.created_at
        },
        unread_count: 0,
        interaction_id: Some(row.id),
        interaction_status: InteractionStatus::parse(&row.status).map(|status| {
            status.as_str().to_string()
        }),
        run_id: Some(row.run_id),
        task_id: None,
        workflow_run_id: None,
        candidate_id: None,
        title: None,
        summary: None,
        snoozed_until: None,
    }
}

fn run_item(
    run: &AgentRun,
    room: &Room,
    agent: Option<&Agent>,
    reason: InboxReason,
    section: InboxSection,
) -> InboxItem {
    InboxItem {
        key: match reason {
            InboxReason::Failed => format!("run:{}:failed", run.id),
            _ => format!("run:{}:running", run.id),
        },
        room_id: room.id,
        room_name: room.name.clone(),
        agent_id: Some(run.agent_id),
        agent_name: agent.map(|agent| agent.name.clone()),
        reason,
        section,
        created_at: if reason == InboxReason::Failed {
            run.finished_at.unwrap_or(run.created_at)
        } else {
            run.created_at
        },
        unread_count: 0,
        interaction_id: None,
        interaction_status: None,
        run_id: Some(run.id),
        task_id: None,
        workflow_run_id: None,
        candidate_id: None,
        title: None,
        summary: None,
        snoozed_until: None,
    }
}

fn task_item(task: &Task, room: &Room, agent: Option<&Agent>, reason: InboxReason) -> InboxItem {
    let suffix = if reason == InboxReason::Review {
        "review"
    } else {
        "blocked"
    };
    InboxItem {
        key: format!("task:{}:{suffix}", task.id),
        room_id: room.id,
        room_name: room.name.clone(),
        agent_id: task.assignee_agent_id,
        agent_name: agent.map(|agent| agent.name.clone()),
        reason,
        section: InboxSection::NeedsYou,
        created_at: task.updated_at,
        unread_count: 0,
        interaction_id: None,
        interaction_status: None,
        run_id: None,
        task_id: Some(task.id),
        workflow_run_id: None,
        candidate_id: None,
        title: None,
        summary: None,
        snoozed_until: None,
    }
}

fn workflow_item(run: &WorkflowRun, room: &Room, reason: InboxReason) -> InboxItem {
    let suffix = match reason {
        InboxReason::Question => "waiting",
        InboxReason::Failed => "failed",
        _ => "paused",
    };
    InboxItem {
        key: format!("workflow:{}:{suffix}", run.id),
        room_id: room.id,
        room_name: room.name.clone(),
        agent_id: None,
        agent_name: None,
        reason,
        section: InboxSection::NeedsYou,
        created_at: run.ended_at.unwrap_or(run.updated_at),
        unread_count: 0,
        interaction_id: None,
        interaction_status: None,
        run_id: None,
        task_id: None,
        workflow_run_id: Some(run.id),
        candidate_id: None,
        title: None,
        summary: None,
        snoozed_until: None,
    }
}

fn candidate_item(candidate: &IntakeCandidate, room: &Room) -> InboxItem {
    InboxItem {
        key: format!("candidate:{}", candidate.id),
        room_id: room.id,
        room_name: room.name.clone(),
        agent_id: None,
        agent_name: None,
        reason: InboxReason::Candidate,
        section: InboxSection::NeedsYou,
        created_at: candidate.created_at,
        unread_count: 0,
        interaction_id: None,
        interaction_status: None,
        run_id: None,
        task_id: None,
        workflow_run_id: None,
        candidate_id: Some(candidate.id),
        title: Some(candidate.title.clone()),
        summary: Some(format!("{} · {}", candidate.source_name, candidate.summary)),
        snoozed_until: None,
    }
}

/// 需要你处理时的排序权重：任务验收/阻塞与来源候选优先，其余按时间。
fn needs_you_rank(reason: InboxReason) -> u8 {
    match reason {
        InboxReason::Review | InboxReason::CollaborationReview | InboxReason::Blocked | InboxReason::Candidate => 0,
        InboxReason::Approval | InboxReason::Question | InboxReason::Failed => 1,
        InboxReason::Unread | InboxReason::Running => 2,
    }
}

fn apply_state(item: &mut InboxItem, state: Option<&InboxStateRow>, now: i64) {
    let Some(state) = state else {
        return;
    };
    match state.status.as_str() {
        INBOX_STATUS_DONE => {
            item.section = InboxSection::Done;
            item.snoozed_until = None;
        }
        INBOX_STATUS_SNOOZED => {
            if let Some(until) = state.snoozed_until {
                if until > now {
                    item.section = InboxSection::Snoozed;
                    item.snoozed_until = Some(until);
                }
            }
        }
        _ => {}
    }
}

fn done_sort_at(item: &InboxItem, states: &HashMap<String, InboxStateRow>) -> i64 {
    states
        .get(&item.key)
        .map(|state| state.updated_at)
        .unwrap_or(item.created_at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::domain::interaction::{InteractionKind, InteractionOption, InteractionRequest};

    fn request(id: &str) -> InteractionRequest {
        InteractionRequest {
            id: id.to_string(),
            kind: InteractionKind::Permission,
            title: "Bash 请求授权".to_string(),
            detail: None,
            options: vec![InteractionOption {
                id: "allow".to_string(),
                label: "允许".to_string(),
                description: None,
                kind: "allow_once".to_string(),
            }],
            expires_at: now_ms() + 300_000,
        }
    }

    async fn service() -> (Db, InboxService) {
        let db = Db::open_in_memory().await.expect("in-memory db");
        sqlx::raw_sql(
            "INSERT INTO agents (id, name, persona, harness, created_at)
             VALUES (1, '小助手', '人设', 'fake', 1);
             INSERT INTO rooms (id, name, workspace_dir, created_at)
             VALUES (1, '研发房', 'E:/tmp/inbox-1', 1);
             INSERT INTO rooms (id, name, workspace_dir, room_type, created_at)
             VALUES (2, '直聊房', 'E:/tmp/inbox-2', 'direct', 1);
             INSERT INTO agent_runs (id, room_id, agent_id, status, prompt, created_at)
             VALUES (1, 1, 1, 'running', '任务', 10);
             INSERT INTO agent_runs
               (id, room_id, agent_id, status, prompt, created_at, finished_at)
             VALUES (2, 1, 1, 'failed', '任务', 20, 30);
             INSERT INTO tasks (id, room_id, title, status, created_at, updated_at)
             VALUES (1, 1, '待验收任务', 'review', 50, 55),
                    (2, 1, '阻塞任务', 'blocked', 56, 57);
             INSERT INTO workflow_runs
               (id, name, version, script_hash, room_id, status, created_at, updated_at)
             VALUES (1, '等待流', 1, 'hash', 1, 'paused', 60, 61),
                    (2, '失败流', 1, 'hash', 1, 'failed', 70, 71),
                    (3, '无等待暂停流', 1, 'hash', 1, 'paused', 80, 81);
             INSERT INTO workflow_steps
               (id, run_id, name, kind, status, started_at)
             VALUES (1, 1, '确认', 'ask', 'waiting', 61);
             INSERT INTO sources
               (id, room_id, kind, name, config_json, mode, rules_text, state_json,
                created_at, updated_at)
             VALUES (1, 1, 'github', '上游仓库', '{}', 'observe', '', '{}', 90, 90);
             INSERT INTO source_triggers
               (id, source_id, external_id, kind, actor, title, body, url,
                payload_json, disposition, created_at)
             VALUES (1, 1, 'issue:1', 'issue', 'alice', '候选来源', '', '',
                     '{}', 'candidate', 90);
             INSERT INTO intake_candidates
               (id, source_id, trigger_id, room_id, status, title, summary, created_at)
             VALUES (1, 1, 1, 1, 'pending', '[#1] 候选任务', '@alice · 正文', 90);
             INSERT INTO messages
               (id, room_id, seq, sender_type, sender_agent_id, status, kind,
                content, created_at)
             VALUES (1, 2, 1, 'agent', 1, 'final', 'reply', '完成', 40);",
        )
        .execute(db.pool())
        .await
        .expect("fixture");
        let service = InboxService::new(
            CollaborationStore::new(db.clone()),
            RoomStore::new(db.clone()),
            AgentStore::new(db.clone()),
            InteractionStore::new(db.clone()),
            RunStore::new(db.clone()),
            TaskStore::new(db.clone()),
            WorkflowStore::new(db.clone()),
            SourceStore::new(db.clone()),
            ReadStateStore::new(db.clone()),
            InboxStateStore::new(db.clone()),
        );
        (db, service)
    }

    fn find_key<'a>(response: &'a InboxResponse, key: &str) -> &'a InboxItem {
        response
            .items
            .iter()
            .find(|item| item.key == key)
            .unwrap_or_else(|| panic!("缺少收件箱项 {key}"))
    }

    #[tokio::test]
    async fn derives_four_sources_into_sections() {
        let (_db, service) = service().await;
        let pending_id = service
            .interactions
            .insert_pending(1, 1, &request("req-1"))
            .await
            .expect("pending");

        let response = service.list().await.expect("list");
        let interaction = find_key(&response, &format!("interaction:{pending_id}"));
        assert_eq!(interaction.section, InboxSection::NeedsYou);
        assert_eq!(interaction.reason, InboxReason::Approval);
        assert_eq!(interaction.agent_name.as_deref(), Some("小助手"));

        let failed = find_key(&response, "run:2:failed");
        assert_eq!(failed.section, InboxSection::NeedsYou);
        assert_eq!(failed.reason, InboxReason::Failed);
        assert_eq!(find_key(&response, "run:1:running").section, InboxSection::Running);

        let unread = find_key(&response, "room:2:unread");
        assert_eq!(unread.reason, InboxReason::Unread);
        assert_eq!(unread.unread_count, 1);

        let review = find_key(&response, "task:1:review");
        assert_eq!(review.reason, InboxReason::Review);
        assert_eq!(review.section, InboxSection::NeedsYou);
        assert_eq!(review.task_id, Some(1));
        let blocked = find_key(&response, "task:2:blocked");
        assert_eq!(blocked.reason, InboxReason::Blocked);
        assert_eq!(blocked.task_id, Some(2));

        let waiting = find_key(&response, "workflow:1:waiting");
        assert_eq!(waiting.reason, InboxReason::Question);
        assert_eq!(waiting.workflow_run_id, Some(1));
        assert_eq!(
            find_key(&response, "workflow:2:failed").reason,
            InboxReason::Failed
        );
        assert_eq!(
            find_key(&response, "workflow:3:paused").reason,
            InboxReason::Blocked
        );
        let candidate = find_key(&response, "candidate:1");
        assert_eq!(candidate.reason, InboxReason::Candidate);
        assert_eq!(candidate.section, InboxSection::NeedsYou);
        assert_eq!(candidate.candidate_id, Some(1));
        assert_eq!(candidate.title.as_deref(), Some("[#1] 候选任务"));
        assert!(candidate
            .summary
            .as_deref()
            .is_some_and(|text| text.contains("上游仓库")));

        let position = |key: &str| {
            response
                .items
                .iter()
                .position(|item| item.key == key)
                .unwrap()
        };
        assert!(
            position("task:1:review") < position("run:2:failed"),
            "任务验收应排在运行失败之前"
        );
        assert!(
            position("candidate:1") < position("run:2:failed"),
            "候选需要人决策，应排在运行失败之前"
        );

        assert_eq!(response.counts.needs_you, 9);
        assert_eq!(response.counts.running, 1);
        assert_eq!(response.counts.snoozed, 0);
        assert_eq!(response.counts.done, 0);
    }

    #[tokio::test]
    async fn done_and_snooze_override_without_touching_sources() {
        let (db, service) = service().await;
        service
            .snooze("room:2:unread", SnoozeUntil::OneHour)
            .await
            .expect("snooze");
        let response = service.list().await.expect("list");
        let unread = find_key(&response, "room:2:unread");
        assert_eq!(unread.section, InboxSection::Snoozed);
        assert!(unread.snoozed_until.is_some());
        assert_eq!(response.counts.snoozed, 1);

        // 到点后自动回原分区。
        service
            .inbox_state
            .set_snoozed("room:2:unread", 1)
            .await
            .expect("expire snooze");
        let response = service.list().await.expect("list expired");
        assert_eq!(
            find_key(&response, "room:2:unread").section,
            InboxSection::NeedsYou
        );

        service.mark_done("run:2:failed").await.expect("done");
        let response = service.list().await.expect("list done");
        assert_eq!(
            find_key(&response, "run:2:failed").section,
            InboxSection::Done
        );
        let status: String = sqlx::query_scalar("SELECT status FROM agent_runs WHERE id = 2")
            .fetch_one(db.pool())
            .await
            .expect("run status");
        assert_eq!(status, "failed", "done 只覆盖展示，不改运行状态");
    }

    #[tokio::test]
    async fn rejects_done_for_pending_and_running() {
        let (_db, service) = service().await;
        let pending_id = service
            .interactions
            .insert_pending(1, 1, &request("req-1"))
            .await
            .expect("pending");
        let key = format!("interaction:{pending_id}");
        assert!(
            service.mark_done(&key).await.is_err(),
            "pending 交互必须回房间处理"
        );
        assert!(service.mark_done("run:1:running").await.is_err());
        service
            .snooze("run:1:running", SnoozeUntil::OneHour)
            .await
            .expect("running snooze");
        assert!(
            service.mark_done("run:1:running").await.is_err(),
            "snoozed 的进行中运行仍不能完成"
        );
        assert!(
            service.snooze(&key, SnoozeUntil::Tomorrow).await.is_ok(),
            "pending 交互可以稍后"
        );

        service.mark_done("run:2:failed").await.expect("done");
        assert!(
            service
                .snooze("run:2:failed", SnoozeUntil::Tomorrow)
                .await
                .is_err(),
            "已处理项不能稍后"
        );
        assert!(service.mark_done("missing:1").await.is_err());
    }

    #[tokio::test]
    async fn terminal_interactions_land_in_done() {
        let (_db, service) = service().await;
        let id = service
            .interactions
            .insert_pending(1, 1, &request("req-1"))
            .await
            .expect("pending");
        service
            .interactions
            .mark_expired(id)
            .await
            .expect("expire");

        let response = service.list().await.expect("list");
        let item = find_key(&response, &format!("interaction:{id}"));
        assert_eq!(item.section, InboxSection::Done);
        assert_eq!(item.interaction_status.as_deref(), Some("expired"));
        assert_eq!(response.counts.done, 1);
    }
}
