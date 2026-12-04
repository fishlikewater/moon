//! 用户消息触发的发言计划。
//!
//! 只决策「谁、按什么顺序、用什么运行选项」，以及暂停成员提示；
//! 系统消息落库与运行入队等执行动作留在 `runner`。

use crate::domain::agent::{Agent, AgentStatus, BuiltinAgentRole};
use crate::domain::room::{Room, RoomNoMentionMode, RoomType};

use super::{moderator_chat_options, RunAgentOptions};

/// 单次发言计划中同一成员的最大条数。
pub(crate) const MAX_TURNS_PER_AGENT: usize = 3;
/// 单次发言计划的最大条数。
pub(crate) const MAX_TURNS_PER_PLAN: usize = 10;
/// 计划中前多少条自动执行；其余等待用户继续放行。
pub(crate) const AUTO_TURNS: usize = 5;

/// 计划内一次发言的批次定位；队列卡显示「第 k/n 位」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SpeechBatchRef {
    /// 触发本次计划的用户消息 id。
    pub batch_id: i64,
    /// 从 1 开始的计划内序号。
    pub index: usize,
    /// 计划总条数（额度应用后）。
    pub total: usize,
}

/// 一次用户消息触发发言的来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpeechTrigger {
    Mention,
    Broadcast,
    Direct,
    Moderator,
}

impl SpeechTrigger {
    /// 暂停提示中的触发标签；与 R3-1a 的既有文案一致。
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Mention => "本次 @",
            Self::Broadcast => "本次广播",
            Self::Direct => "本次直聊",
            Self::Moderator => "主持人接管",
        }
    }
}

/// 计划中的一次发言：目标成员、指令与运行选项。
#[derive(Clone)]
pub(crate) struct SpeechTurn {
    pub agent: Agent,
    pub instruction: String,
    pub options: RunAgentOptions,
}

/// 一条用户消息产生的有序发言集合与需要落库的提示。
#[derive(Clone)]
pub(crate) struct SpeechPlan {
    pub trigger: SpeechTrigger,
    pub turns: Vec<SpeechTurn>,
    pub notices: Vec<String>,
}

impl SpeechPlan {
    fn empty(trigger: SpeechTrigger) -> Self {
        Self {
            trigger,
            turns: Vec::new(),
            notices: Vec::new(),
        }
    }

    /// 应用单次计划额度：同一成员最多 3 条、总数最多 10 条；
    /// 保持既有顺序，返回被丢弃的条数。
    pub(crate) fn apply_quota(&mut self) -> usize {
        let before = self.turns.len();
        let mut per_agent: std::collections::HashMap<i64, usize> =
            std::collections::HashMap::new();
        self.turns.retain(|turn| {
            let kept = per_agent.entry(turn.agent.id).or_insert(0);
            if *kept >= MAX_TURNS_PER_AGENT {
                return false;
            }
            *kept += 1;
            true
        });
        self.turns.truncate(MAX_TURNS_PER_PLAN);
        before - self.turns.len()
    }
}

/// 无 @ 路径的结果：要么有可执行计划，要么房间缺少内置主持人。
#[derive(Clone)]
pub(crate) enum NoMentionPlan {
    Plan(SpeechPlan),
    MissingModerator,
}

/// @ 提及：按 `parse_mention_targets` 的顺序逐个发言；暂停成员只留提示。
pub(crate) fn plan_mention_speech(
    room: &Room,
    agents: Vec<Agent>,
    instruction: String,
    trigger_message_id: i64,
) -> SpeechPlan {
    build_turn_plan(
        room,
        agents,
        instruction,
        trigger_message_id,
        SpeechTrigger::Mention,
    )
}

/// 话题 @ 提及：只按提及路由，所有成员（含主持人）走普通聊天选项。
///
/// 话题不触发无 @ 广播、讨论/任务/委派协议；运行选项统一带线程根。
pub(crate) fn plan_thread_speech(
    agents: Vec<Agent>,
    instruction: String,
    trigger_message_id: i64,
    thread_root_id: i64,
) -> SpeechPlan {
    let (paused, active): (Vec<_>, Vec<_>) = agents
        .into_iter()
        .partition(|agent| agent.status == AgentStatus::Paused);
    let mut plan = SpeechPlan::empty(SpeechTrigger::Mention);
    if !paused.is_empty() {
        let names = paused
            .iter()
            .map(|agent| agent.name.as_str())
            .collect::<Vec<_>>()
            .join("、");
        // 话题内不把暂停提示写进主线；提示留在计划里供调用方记录日志。
        plan.notices.push(format!("以下成员已暂停，本次 @ 已跳过：{names}"));
    }
    plan.turns = active
        .into_iter()
        .map(|agent| SpeechTurn {
            agent,
            instruction: instruction.clone(),
            options: RunAgentOptions {
                source_message_id: Some(trigger_message_id),
                thread_root_id: Some(thread_root_id),
                ..RunAgentOptions::default()
            },
        })
        .collect();
    plan
}

/// 无 @ 路径：直聊单发、`all` 广播、`mentioned` 空计划或主持人单发。
pub(crate) fn plan_no_mention_speech(
    room: &Room,
    members: &[Agent],
    instruction: String,
    trigger_message_id: i64,
) -> NoMentionPlan {
    if room.room_type == RoomType::Direct {
        let Some(member) = members.first().cloned() else {
            return NoMentionPlan::Plan(SpeechPlan::empty(SpeechTrigger::Direct));
        };
        // 直聊始终是普通聊天：即使唯一成员是内置主持人，也不能套用
        // 主持人协议（否则会触发讨论/任务/委派解析）。
        let plan = SpeechPlan {
            trigger: SpeechTrigger::Direct,
            turns: vec![plain_turn(member, instruction, trigger_message_id)],
            notices: Vec::new(),
        };
        return NoMentionPlan::Plan(plan);
    }

    match room.no_mention_mode {
        RoomNoMentionMode::Mentioned => {
            let mut plan = SpeechPlan::empty(SpeechTrigger::Mention);
            plan.notices
                .push("未点名成员，本次消息不会触发回复".to_string());
            NoMentionPlan::Plan(plan)
        }
        RoomNoMentionMode::All => {
            let mut partners: Vec<Agent> = members
                .iter()
                .filter(|member| member.builtin_role.is_none())
                .cloned()
                .collect();
            partners.sort_by_key(|member| member.id);
            NoMentionPlan::Plan(build_turn_plan(
                room,
                partners,
                instruction,
                trigger_message_id,
                SpeechTrigger::Broadcast,
            ))
        }
        RoomNoMentionMode::Moderator => {
            let Some(moderator) = members
                .iter()
                .find(|member| member.builtin_role == Some(BuiltinAgentRole::Moderator))
                .cloned()
            else {
                return NoMentionPlan::MissingModerator;
            };
            let plan = SpeechPlan {
                trigger: SpeechTrigger::Moderator,
                turns: vec![moderator_turn(
                    &room,
                    moderator,
                    instruction,
                    trigger_message_id,
                )],
                notices: Vec::new(),
            };
            NoMentionPlan::Plan(plan)
        }
    }
}

fn build_turn_plan(
    room: &Room,
    agents: Vec<Agent>,
    instruction: String,
    trigger_message_id: i64,
    trigger: SpeechTrigger,
) -> SpeechPlan {
    let (paused, active): (Vec<_>, Vec<_>) = agents
        .into_iter()
        .partition(|agent| agent.status == AgentStatus::Paused);
    let mut plan = SpeechPlan::empty(trigger);
    if !paused.is_empty() {
        let names = paused
            .iter()
            .map(|agent| agent.name.as_str())
            .collect::<Vec<_>>()
            .join("、");
        plan.notices.push(format!(
            "以下成员已暂停，{} 已跳过：{names}",
            trigger.label()
        ));
    }
    plan.turns = active
        .into_iter()
        .map(|agent| turn(room, agent, instruction.clone(), trigger_message_id))
        .collect();
    plan
}

fn turn(room: &Room, agent: Agent, instruction: String, trigger_message_id: i64) -> SpeechTurn {
    if agent.builtin_role == Some(BuiltinAgentRole::Moderator) {
        moderator_turn(room, agent, instruction, trigger_message_id)
    } else {
        plain_turn(agent, instruction, trigger_message_id)
    }
}

/// 普通聊天选项：只关联触发消息，不启用主持人协议。
fn plain_turn(agent: Agent, instruction: String, trigger_message_id: i64) -> SpeechTurn {
    SpeechTurn {
        agent,
        instruction,
        options: RunAgentOptions {
            source_message_id: Some(trigger_message_id),
            ..RunAgentOptions::default()
        },
    }
}

/// 主持人协议选项：不流式输出结构化块，终态解析讨论/任务/委派动作。
fn moderator_turn(
    room: &Room,
    moderator: Agent,
    instruction: String,
    trigger_message_id: i64,
) -> SpeechTurn {
    SpeechTurn {
        agent: moderator,
        instruction,
        options: moderator_chat_options(room, trigger_message_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::agent::HarnessKind;
    use crate::domain::room::{RoomPermissionMode, RoomType};

    fn agent(id: i64, name: &str) -> Agent {
        Agent {
            id,
            name: name.to_string(),
            persona: String::new(),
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

    fn moderator(id: i64, name: &str) -> Agent {
        Agent {
            builtin_role: Some(BuiltinAgentRole::Moderator),
            ..agent(id, name)
        }
    }

    fn plan_room(no_mention_mode: RoomNoMentionMode) -> Room {
        Room {
            id: 1,
            name: "计划房".to_string(),
            workspace_dir: "E:/tmp/plan".to_string(),
            workspace_dirs: vec!["E:/tmp/plan".to_string()],
            moderator_agent_id: Some(3),
            member_ids: vec![1, 2, 3],
            no_mention_mode,
            discussion_max_rounds: 5,
            permission_mode: RoomPermissionMode::Auto,
            created_at: 0,
            archived_at: None,
            last_activity_at: None,
            room_type: RoomType::Group,
        }
    }

    fn expect_plan(plan: NoMentionPlan) -> SpeechPlan {
        match plan {
            NoMentionPlan::Plan(plan) => plan,
            NoMentionPlan::MissingModerator => panic!("应返回发言计划"),
        }
    }

    #[test]
    fn mention_plan_preserves_text_order_and_moderator_options() {
        let room = plan_room(RoomNoMentionMode::Mentioned);
        let members = vec![agent(1, "甲"), agent(2, "乙"), moderator(3, "主持人")];
        let mentions = super::super::parse_mention_targets("@乙 与 @主持人 和 @甲", &members);

        let plan = plan_mention_speech(&room, mentions, "指令".to_string(), 7);

        assert_eq!(plan.trigger, SpeechTrigger::Mention);
        assert_eq!(
            plan.turns.iter().map(|turn| turn.agent.id).collect::<Vec<_>>(),
            vec![2, 3, 1]
        );
        assert!(plan.turns[1].options.moderator_chat, "主持人使用主持人协议");
        assert!(!plan.turns[0].options.moderator_chat);
        assert_eq!(plan.turns[0].options.source_message_id, Some(7));
        assert!(plan.turns.iter().all(|turn| turn.instruction == "指令"));
        assert!(plan.notices.is_empty());
    }

    #[test]
    fn broadcast_plan_orders_partners_by_id_without_moderator() {
        let room = plan_room(RoomNoMentionMode::All);
        let members = vec![agent(2, "乙"), moderator(3, "主持人"), agent(1, "甲")];

        let plan = expect_plan(plan_no_mention_speech(
            &room,
            &members,
            "广播".to_string(),
            9,
        ));

        assert_eq!(plan.trigger, SpeechTrigger::Broadcast);
        assert_eq!(
            plan.turns.iter().map(|turn| turn.agent.id).collect::<Vec<_>>(),
            vec![1, 2],
            "按成员 id 升序并排除主持人"
        );
        assert!(plan.turns.iter().all(|turn| !turn.options.moderator_chat));
        assert!(plan.notices.is_empty(), "all 广播不应产生未点名提示");
    }

    #[test]
    fn paused_targets_become_notices() {
        let room = plan_room(RoomNoMentionMode::All);
        let mut paused = agent(2, "乙");
        paused.status = AgentStatus::Paused;
        let members = vec![agent(1, "甲"), paused, agent(4, "丙")];

        let plan = expect_plan(plan_no_mention_speech(
            &room,
            &members,
            "广播".to_string(),
            9,
        ));

        assert_eq!(
            plan.turns.iter().map(|turn| turn.agent.id).collect::<Vec<_>>(),
            vec![1, 4]
        );
        assert_eq!(
            plan.notices,
            vec!["以下成员已暂停，本次广播 已跳过：乙".to_string()]
        );

        let mention_plan = plan_mention_speech(
            &room,
            vec![paused_member()],
            "指令".to_string(),
            10,
        );
        assert!(mention_plan.turns.is_empty());
        assert_eq!(
            mention_plan.notices,
            vec!["以下成员已暂停，本次 @ 已跳过：乙".to_string()]
        );
    }

    fn paused_member() -> Agent {
        let mut member = agent(2, "乙");
        member.status = AgentStatus::Paused;
        member
    }

    fn turn(member: Agent) -> SpeechTurn {
        SpeechTurn {
            agent: member,
            instruction: "指令".to_string(),
            options: RunAgentOptions::default(),
        }
    }

    #[test]
    fn quota_limits_per_agent_and_total() {
        let mut per_agent = SpeechPlan {
            trigger: SpeechTrigger::Mention,
            turns: (0..4).map(|_| turn(agent(1, "甲"))).collect(),
            notices: Vec::new(),
        };
        assert_eq!(per_agent.apply_quota(), 1);
        assert_eq!(per_agent.turns.len(), MAX_TURNS_PER_AGENT, "同一成员最多 3 条");

        let mut wide = SpeechPlan {
            trigger: SpeechTrigger::Broadcast,
            turns: (0..11).map(|id| turn(agent(id + 1, "成员"))).collect(),
            notices: Vec::new(),
        };
        assert_eq!(wide.apply_quota(), 1);
        assert_eq!(wide.turns.len(), MAX_TURNS_PER_PLAN, "单次计划最多 10 条");
        assert_eq!(wide.turns[0].agent.id, 1);
        assert_eq!(wide.turns[9].agent.id, 10);
    }

    #[test]
    fn mentioned_mode_posts_unmentioned_notice() {
        let room = plan_room(RoomNoMentionMode::Mentioned);
        let plan = expect_plan(plan_no_mention_speech(
            &room,
            &[agent(1, "甲")],
            "普通消息".to_string(),
            15,
        ));
        assert_eq!(plan.trigger, SpeechTrigger::Mention);
        assert!(plan.turns.is_empty());
        assert_eq!(
            plan.notices,
            vec!["未点名成员，本次消息不会触发回复".to_string()]
        );
    }

    #[test]
    fn direct_and_moderator_plans_have_single_turn() {
        let mut direct_room = plan_room(RoomNoMentionMode::Mentioned);
        direct_room.room_type = RoomType::Direct;
        let direct = expect_plan(plan_no_mention_speech(
            &direct_room,
            &[agent(5, "唯一")],
            "你好".to_string(),
            11,
        ));
        assert_eq!(direct.trigger, SpeechTrigger::Direct);
        assert_eq!(direct.turns.len(), 1);
        assert_eq!(direct.turns[0].agent.id, 5);
        assert!(!direct.turns[0].options.moderator_chat);
        assert!(direct.notices.is_empty(), "直聊不应产生未点名提示");

        let group = plan_room(RoomNoMentionMode::Moderator);
        let moderator_plan = expect_plan(plan_no_mention_speech(
            &group,
            &[agent(1, "甲"), moderator(3, "主持人")],
            "接管".to_string(),
            12,
        ));
        assert_eq!(moderator_plan.trigger, SpeechTrigger::Moderator);
        assert_eq!(moderator_plan.turns.len(), 1);
        assert_eq!(moderator_plan.turns[0].agent.id, 3);
        assert!(moderator_plan.turns[0].options.moderator_chat);
        assert_eq!(moderator_plan.turns[0].options.moderator_trigger_message_id, Some(12));
        assert!(
            moderator_plan.notices.is_empty(),
            "moderator 接管不应产生未点名提示"
        );
    }

    #[test]
    fn direct_chat_with_builtin_moderator_member_stays_plain() {
        let mut direct_room = plan_room(RoomNoMentionMode::Mentioned);
        direct_room.room_type = RoomType::Direct;
        direct_room.moderator_agent_id = None;

        let plan = expect_plan(plan_no_mention_speech(
            &direct_room,
            &[moderator(3, "主持人")],
            "你好".to_string(),
            21,
        ));

        assert_eq!(plan.trigger, SpeechTrigger::Direct);
        assert_eq!(plan.turns.len(), 1);
        assert!(
            !plan.turns[0].options.moderator_chat,
            "直聊即使成员是内置主持人也走普通聊天"
        );
        assert_eq!(plan.turns[0].options.moderator_trigger_message_id, None);
        assert_eq!(plan.turns[0].options.source_message_id, Some(21));
    }

    #[test]
    fn mentioned_mode_yields_empty_plan_and_missing_moderator_is_reported() {
        let room = plan_room(RoomNoMentionMode::Mentioned);
        let plan = expect_plan(plan_no_mention_speech(
            &room,
            &[agent(1, "甲")],
            "普通消息".to_string(),
            13,
        ));
        assert_eq!(plan.trigger, SpeechTrigger::Mention);
        assert!(plan.turns.is_empty());
        assert_eq!(
            plan.notices,
            vec!["未点名成员，本次消息不会触发回复".to_string()]
        );

        let moderator_room = plan_room(RoomNoMentionMode::Moderator);
        assert!(matches!(
            plan_no_mention_speech(&moderator_room, &[agent(1, "甲")], "接管".to_string(), 14),
            NoMentionPlan::MissingModerator
        ));
    }
}
