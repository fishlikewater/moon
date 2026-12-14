//! 数据库迁移：v1–v10 DDL（历史契约来自已移除的 TypeScript 后端）。
//!
//! 契约保持：
//! - 版本号存放在 `PRAGMA user_version`，按版本单调递增执行；
//! - 每个版本的全部语句与版本号推进在同一事务内，失败整体回滚；
//! - `ADD COLUMN` 做幂等检查，允许回退 `user_version` 后重跑；
//! - 已发布的语句不可修改，结构变更只能追加新版本。

use sqlx::sqlite::Sqlite;
use sqlx::{Row, SqlitePool, Transaction};

use crate::error::AppResult;

pub const LATEST_VERSION: i64 = 60;

enum Step {
    /// 一段可包含多条语句的 DDL/DML。
    Sql(&'static str),
    /// 幂等追加列；`PRAGMA table_info` 已存在该列时跳过。
    AddColumn {
        table: &'static str,
        column: &'static str,
        definition: &'static str,
    },
    /// v3：回填 v2 之前写入消息的 `task_id`。
    BackfillTaskIds,
}

struct Migration {
    version: i64,
    steps: &'static [Step],
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        steps: &[Step::Sql(V1)],
    },
    Migration {
        version: 2,
        steps: &[Step::Sql(V2)],
    },
    Migration {
        version: 3,
        steps: &[Step::BackfillTaskIds],
    },
    Migration {
        version: 4,
        steps: &[
            Step::AddColumn {
                table: "agents",
                column: "builtin_role",
                definition: "TEXT",
            },
            Step::Sql(V4_INDEX),
            Step::AddColumn {
                table: "rooms",
                column: "reply_mode",
                definition: "TEXT NOT NULL DEFAULT 'mentions'",
            },
            Step::AddColumn {
                table: "tasks",
                column: "plan_json",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "tasks",
                column: "created_by_agent_id",
                definition: "INTEGER REFERENCES agents (id)",
            },
        ],
    },
    Migration {
        version: 5,
        steps: &[
            Step::Sql(V5_TABLES),
            Step::AddColumn {
                table: "messages",
                column: "discussion_id",
                definition: "INTEGER REFERENCES discussions (id)",
            },
            Step::AddColumn {
                table: "messages",
                column: "discussion_round",
                definition: "INTEGER",
            },
            Step::AddColumn {
                table: "messages",
                column: "discussion_stance",
                definition:
                    "TEXT CHECK (discussion_stance IN ('propose', 'support', 'oppose', 'question'))",
            },
            Step::AddColumn {
                table: "messages",
                column: "discussion_reply_to_message_id",
                definition: "INTEGER REFERENCES messages (id)",
            },
            Step::AddColumn {
                table: "messages",
                column: "discussion_stop_vote",
                definition: "TEXT CHECK (discussion_stop_vote IN ('continue', 'stop'))",
            },
            Step::AddColumn {
                table: "messages",
                column: "discussion_stop_reason",
                definition: "TEXT",
            },
            Step::Sql(V5_MESSAGE_INDEX),
        ],
    },
    Migration {
        version: 6,
        steps: &[Step::AddColumn {
            table: "rooms",
            column: "discussion_max_rounds",
            definition: "INTEGER NOT NULL DEFAULT 5",
        }],
    },
    Migration {
        version: 7,
        steps: &[
            Step::Sql(V7_TABLES),
            Step::AddColumn {
                table: "messages",
                column: "collaboration_batch_id",
                definition: "INTEGER REFERENCES collaboration_batches (id)",
            },
            Step::AddColumn {
                table: "messages",
                column: "collaboration_round",
                definition: "INTEGER",
            },
            Step::AddColumn {
                table: "messages",
                column: "collaboration_role",
                definition:
                    "TEXT CHECK (collaboration_role IN ('assignment', 'summary', 'system'))",
            },
            Step::Sql(V7_MESSAGE_INDEX),
        ],
    },
    Migration {
        version: 8,
        steps: &[
            Step::AddColumn {
                table: "messages",
                column: "kind",
                definition: "TEXT NOT NULL DEFAULT 'reply' CHECK (kind IN ('reply', 'progress'))",
            },
            Step::AddColumn {
                table: "messages",
                column: "run_id",
                definition: "INTEGER REFERENCES agent_runs (id)",
            },
            Step::Sql(V8_INDEX),
        ],
    },
    Migration {
        version: 9,
        steps: &[
            Step::Sql(V9_TABLES),
            Step::AddColumn {
                table: "room_members",
                column: "reuse_session",
                definition: "INTEGER NOT NULL DEFAULT 0",
            },
            Step::AddColumn {
                table: "agent_runs",
                column: "harness_session_id",
                definition: "TEXT",
            },
        ],
    },
    Migration {
        version: 10,
        steps: &[Step::AddColumn {
            table: "rooms",
            column: "permission_mode",
            definition:
                "TEXT NOT NULL DEFAULT 'full' CHECK (permission_mode IN ('plan','auto','full'))",
        }],
    },
    Migration {
        version: 11,
        steps: &[
            Step::AddColumn {
                table: "rooms",
                column: "workspace_dirs",
                definition: "TEXT",
            },
            Step::Sql(BACKFILL_WORKSPACE_DIRS),
        ],
    },
    Migration {
        version: 12,
        steps: &[
            Step::Sql(V12_TABLES),
            Step::AddColumn {
                table: "agents",
                column: "custom_harness_id",
                definition: "INTEGER REFERENCES custom_harnesses (id)",
            },
        ],
    },
    Migration {
        version: 13,
        steps: &[Step::Sql(V13_SETTINGS)],
    },
    Migration {
        version: 14,
        steps: &[
            Step::AddColumn {
                table: "custom_harnesses",
                column: "capabilities_json",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "custom_harnesses",
                column: "probed_at",
                definition: "INTEGER",
            },
        ],
    },
    Migration {
        version: 15,
        steps: &[Step::Sql(V15_ATTACHMENTS)],
    },
    Migration {
        version: 16,
        steps: &[
            Step::AddColumn {
                table: "agent_runs",
                column: "token_count",
                definition: "INTEGER",
            },
            Step::AddColumn {
                table: "agent_runs",
                column: "context_size",
                definition: "INTEGER",
            },
        ],
    },
    Migration {
        version: 17,
        steps: &[
            Step::AddColumn {
                table: "messages",
                column: "reply_to_message_id",
                // 不建外键：目标被清理后保留 id，前端据此显示「原消息已清理」。
                definition: "INTEGER",
            },
            Step::Sql(V17_REACTIONS),
        ],
    },
    Migration {
        version: 18,
        steps: &[
            Step::AddColumn {
                table: "rooms",
                column: "queue_paused",
                definition: "INTEGER NOT NULL DEFAULT 0",
            },
            Step::Sql(V18_QUEUE_JOBS),
        ],
    },
    Migration {
        version: 19,
        steps: &[Step::AddColumn {
            table: "agents",
            column: "workspace_dir",
            definition: "TEXT",
        }],
    },
    Migration {
        version: 20,
        steps: &[
            Step::AddColumn {
                table: "tasks",
                column: "priority",
                definition: "TEXT NOT NULL DEFAULT 'normal'",
            },
            Step::AddColumn {
                table: "tasks",
                column: "assignee_agent_id",
                definition: "INTEGER",
            },
            Step::AddColumn {
                table: "tasks",
                column: "due_at",
                definition: "INTEGER",
            },
            Step::AddColumn {
                table: "tasks",
                column: "scheduled_at",
                definition: "INTEGER",
            },
            Step::Sql(
                "CREATE INDEX IF NOT EXISTS idx_tasks_scheduled
                 ON tasks (status, scheduled_at);",
            ),
        ],
    },
    Migration {
        version: 21,
        steps: &[
            Step::AddColumn {
                table: "agent_sessions",
                column: "last_context_message_id",
                definition: "INTEGER NOT NULL DEFAULT 0",
            },
            Step::Sql(V21_CONTEXT_WATERMARK),
        ],
    },
    Migration {
        version: 22,
        steps: &[Step::AddColumn {
            table: "rooms",
            column: "history_start_message_id",
            definition: "INTEGER NOT NULL DEFAULT 0",
        }],
    },
    Migration {
        version: 23,
        steps: &[
            Step::AddColumn {
                table: "custom_harnesses",
                column: "probe_error",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "custom_harnesses",
                column: "probe_failed_at",
                definition: "INTEGER",
            },
        ],
    },
    Migration {
        version: 24,
        steps: &[Step::Sql(V24_API_PROVIDERS)],
    },
    Migration {
        // v25：房间类型；旧数据全部落为 group（普通房间），直聊为 direct。
        // 直聊按成员反查（get_direct_for_agent）走 room_members.agent_id，
        // 复合主键 (room_id, agent_id) 不能覆盖该方向，补单列索引避免全表扫描。
        version: 25,
        steps: &[
            Step::AddColumn {
                table: "rooms",
                column: "room_type",
                definition:
                    "TEXT NOT NULL DEFAULT 'group' CHECK (room_type IN ('group', 'direct'))",
            },
            Step::Sql(V25_ROOM_MEMBERS_AGENT_INDEX),
        ],
    },
    Migration {
        // v26：记录会话已成功投递的 system prompt hash；复用会话据此判断
        // 人设是否已在 harness 上下文中，避免每轮重复。
        version: 26,
        steps: &[Step::AddColumn {
            table: "agent_sessions",
            column: "system_prompt_hash",
            definition: "TEXT",
        }],
    },
    Migration {
        // v27：运行前后 Git 工作区检查点（隐藏 ref 的 commit SHA）；
        // 旧运行与非 Git 工作区保持空值。
        version: 27,
        steps: &[
            Step::AddColumn {
                table: "agent_runs",
                column: "checkpoint_before",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "agent_runs",
                column: "checkpoint_after",
                definition: "TEXT",
            },
        ],
    },
    Migration {
        // v28：任务级 worktree 路径与分支；未启用 worktree 的任务保持空值。
        version: 28,
        steps: &[
            Step::AddColumn {
                table: "tasks",
                column: "worktree_path",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "tasks",
                column: "worktree_branch",
                definition: "TEXT",
            },
        ],
    },
    Migration {
        // v29：记录运行检查点所属工作区；任务 worktree 清理后回退必须 fail closed，
        // 不能把历史快照套到房间主工作区。
        version: 29,
        steps: &[Step::AddColumn {
            table: "agent_runs",
            column: "checkpoint_workspace",
            definition: "TEXT",
        }],
    },
    Migration {
        // v30：远程访问设备会话；令牌只存 SHA-256 哈希，撤销用 revoked_at 标记。
        version: 30,
        steps: &[Step::Sql(V30_REMOTE_DEVICES)],
    },
    Migration {
        // v31：房间 webhook 凭据与投递幂等记录；凭据只存哈希，房间删除级联清理。
        version: 31,
        steps: &[Step::Sql(V31_ROOM_WEBHOOKS)],
    },
    Migration {
        // v32：脚本化工作流运行与命名步骤；步骤结果用于重启后重放去重。
        version: 32,
        steps: &[Step::Sql(V32_WORKFLOW_RUNS)],
    },
    Migration {
        // v33：工作流触发器凭据与投递幂等；凭据只存哈希，房间删除级联清理。
        version: 33,
        steps: &[Step::Sql(V33_WORKFLOW_TRIGGERS)],
    },
    Migration {
        // v34：队列任务关联触发它的用户消息；编辑排队消息需要稳定定位。
        version: 34,
        steps: &[Step::AddColumn {
            table: "room_queue_jobs",
            column: "message_id",
            definition: "INTEGER",
        }],
    },
    Migration {
        // v35：发送幂等键与运行失败分类。幂等键只在同一房间内唯一，
        // 部分索引让未携带键的旧消息互不冲突。
        version: 35,
        steps: &[
            Step::AddColumn {
                table: "messages",
                column: "idempotency_key",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "agent_runs",
                column: "failure_kind",
                definition: "TEXT",
            },
            Step::Sql(V35_MESSAGE_IDEMPOTENCY),
        ],
    },
    Migration {
        // v36：用量成本。运行快照模型 id 与单价，历史改价不影响旧运行；
        // 旧运行两列为空，仍保留 token 但按未定价统计。
        version: 36,
        steps: &[
            Step::AddColumn {
                table: "agent_runs",
                column: "model_id",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "agent_runs",
                column: "model_price_micros",
                definition: "INTEGER",
            },
            Step::Sql(V36_MODEL_PRICES),
        ],
    },
    Migration {
        // v37：最近一次 initialize 宣告的认证方式；探测失败也要保留，
        // 供认证引导生成按钮。旧行为空，按空数组读取。
        version: 37,
        steps: &[Step::AddColumn {
            table: "custom_harnesses",
            column: "auth_methods_json",
            definition: "TEXT",
        }],
    },
    Migration {
        // v38：智能体技能绑定白名单。NULL（旧行）= 全部技能，[] = 不注入，
        // 数组 = 只注入同名技能；编解码在 store 层完成。
        version: 38,
        steps: &[Step::AddColumn {
            table: "agents",
            column: "skills_json",
            definition: "TEXT",
        }],
    },
    Migration {
        // v39：运行模型尝试链。NULL（旧行）= 空数组，数组元素为
        // `{ model, failureKind, error }`；编解码在 store 层完成。
        version: 39,
        steps: &[Step::AddColumn {
            table: "agent_runs",
            column: "model_attempts_json",
            definition: "TEXT",
        }],
    },
    Migration {
        // v40：智能体启用状态。旧行默认 active；paused 后不再接受新运行。
        version: 40,
        steps: &[Step::AddColumn {
            table: "agents",
            column: "status",
            definition: "TEXT NOT NULL DEFAULT 'active'",
        }],
    },
    Migration {
        // v41：成员级例行任务。room_id 固定指向智能体直聊；删除智能体或
        // 直聊时级联清理，调度只扫描 enabled + next_run_at。
        version: 41,
        steps: &[Step::Sql(V41_AGENT_ROUTINES)],
    },
    Migration {
        // v42：房间无 @ 模式。新增 no_mention_mode 并从旧 reply_mode 回填
        // （mentions→mentioned、moderator→moderator）；旧列保留但不再读写。
        version: 42,
        steps: &[
            Step::AddColumn {
                table: "rooms",
                column: "no_mention_mode",
                definition: "TEXT NOT NULL DEFAULT 'mentioned'",
            },
            Step::Sql(V42_BACKFILL_NO_MENTION_MODE),
        ],
    },
    Migration {
        // v43：话题。messages.thread_root_id 指向根消息；deleted_at 是单条
        // 软删时间。agent_sessions 增加线程键，active 唯一索引按
        // COALESCE(thread_root_id, 0) 重建，主线会话仍保持 (room, agent) 唯一。
        // 两列都不加自引用外键：房间删除会批量删除消息，避免外键顺序阻塞。
        version: 43,
        steps: &[
            Step::AddColumn {
                table: "messages",
                column: "thread_root_id",
                definition: "INTEGER",
            },
            Step::AddColumn {
                table: "messages",
                column: "deleted_at",
                definition: "INTEGER",
            },
            Step::AddColumn {
                table: "agent_sessions",
                column: "thread_root_id",
                definition: "INTEGER",
            },
            Step::Sql(V43_THREAD_INDEXES),
        ],
    },
    Migration {
        // v44：委派单步交互。批次记录等待态、待执行指派与本轮概述；指派记录
        // 实际开始时间、返工次数与本次返工要求。旧批次默认非等待、旧指派
        // attempt=1，保持可读。
        version: 44,
        steps: &[
            Step::AddColumn {
                table: "collaboration_batches",
                column: "awaiting_step",
                definition: "INTEGER NOT NULL DEFAULT 0",
            },
            Step::AddColumn {
                table: "collaboration_batches",
                column: "pending_assignment_id",
                definition: "INTEGER",
            },
            Step::AddColumn {
                table: "collaboration_batches",
                column: "round_summary",
                definition: "TEXT NOT NULL DEFAULT ''",
            },
            Step::AddColumn {
                table: "collaboration_assignments",
                column: "started_at",
                definition: "INTEGER",
            },
            Step::AddColumn {
                table: "collaboration_assignments",
                column: "attempt",
                definition: "INTEGER NOT NULL DEFAULT 1",
            },
            Step::AddColumn {
                table: "collaboration_assignments",
                column: "feedback",
                definition: "TEXT",
            },
        ],
    },
    Migration {
        // v45：交互（权限审批）持久化。运行期仍以内存登记为权威，此表负责
        // 跨端查询、重启恢复与无主重试；状态迁移只允许从 pending 出发。
        version: 45,
        steps: &[Step::Sql(V45_INTERACTIONS)],
    },
    Migration {
        // v46：房间读位；以消息 id 为权威，seq 仅用于展示。
        version: 46,
        steps: &[Step::Sql(V46_ROOM_READ_STATE)],
    },
    Migration {
        // v47：收件箱覆盖状态；只存 done/snoozed，不改源数据。
        version: 47,
        steps: &[Step::Sql(V47_INBOX_STATE)],
    },
    Migration {
        // v48：房间归档时间；只收起列表，不删历史。
        version: 48,
        steps: &[Step::AddColumn {
            table: "rooms",
            column: "archived_at",
            definition: "INTEGER",
        }],
    },
    Migration {
        // v49：消息/任务/会话全文索引；external content 与触发器跟随写路径，
        // 迁移末尾回填历史数据。会话索引额外带房间/智能体名，改名时重建。
        version: 49,
        steps: &[Step::Sql(V49_SEARCH)],
    },
    Migration {
        // v50：运行活动持久化；广播前落库，重启后运行详情仍可回看。
        version: 50,
        steps: &[Step::Sql(V50_RUN_ACTIVITIES)],
    },
    Migration {
        // v51：消息删除审计；软删前正文入审计表，恢复时取最新一条回填。
        version: 51,
        steps: &[Step::Sql(V51_MESSAGE_DELETIONS)],
    },
    Migration {
        // v52：会话来源 harness；切换后重建的会话记录旧 harness，供首轮交接摘要使用。
        version: 52,
        steps: &[Step::AddColumn {
            table: "agent_sessions",
            column: "handover_from_harness",
            definition: "TEXT",
        }],
    },
    Migration {
        // v53：受控记忆条目；软撤销保留审计，未撤销条目参与 system prompt 组合。
        version: 53,
        steps: &[Step::Sql(V53_AGENT_MEMORY_ENTRIES)],
    },
    Migration {
        // v54：执行器任务作用域会话；同房间/智能体/话题/任务各自唯一。
        version: 54,
        steps: &[
            Step::AddColumn {
                table: "agent_sessions",
                column: "executor_task_id",
                definition: "INTEGER REFERENCES tasks(id) ON DELETE CASCADE",
            },
            Step::Sql(V54_EXECUTOR_SESSION_SCOPE),
        ],
    },
    Migration {
        // v55：运行控制面汇报；每次 report 追加一行，最新状态为准。
        version: 55,
        steps: &[Step::Sql(V55_RUN_REPORTS)],
    },
    Migration {
        // v56：任务与话题绑定；同一任务同一话题只保留一行。
        version: 56,
        steps: &[Step::Sql(V56_TASK_THREAD_SUBSCRIPTIONS)],
    },
    Migration {
        // v57：外部来源、触发记录、候选与任务来源字段。
        version: 57,
        steps: &[
            Step::AddColumn {
                table: "tasks",
                column: "source_kind",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "tasks",
                column: "source_ref",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "tasks",
                column: "source_actor",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "tasks",
                column: "policy_version",
                definition: "TEXT",
            },
            Step::Sql(V57_SOURCES),
        ],
    },
    Migration {
        // v58：终态回调配置与投递记录。
        version: 58,
        steps: &[
            Step::AddColumn {
                table: "room_webhooks",
                column: "callback_url",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "room_webhooks",
                column: "callback_secret",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "workflow_triggers",
                column: "callback_url",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "workflow_triggers",
                column: "callback_secret",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "workflow_runs",
                column: "trigger_id",
                definition: "INTEGER",
            },
            Step::Sql(V58_CALLBACK_DELIVERIES),
        ],
    },
    Migration {
        // v59：任务规则文本；进入主持人任务提示词与执行器上下文。
        version: 59,
        steps: &[Step::AddColumn {
            table: "tasks",
            column: "rules",
            definition: "TEXT NOT NULL DEFAULT ''",
        }],
    },
    Migration {
        // v60：运行活动结构化字段；工具活动按 id 配对，输入保存为 JSON 文本。
        version: 60,
        steps: &[
            Step::AddColumn {
                table: "run_activities",
                column: "tool_call_id",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "run_activities",
                column: "tool_name",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "run_activities",
                column: "input_json",
                definition: "TEXT",
            },
            Step::AddColumn {
                table: "run_activities",
                column: "ok",
                definition: "INTEGER",
            },
        ],
    },
];

/// v54：执行器会话唯一键；`COALESCE(executor_task_id,0)` 让普通会话（NULL）
/// 与任务执行器会话（正数）各自唯一，可重放。
const V54_EXECUTOR_SESSION_SCOPE: &str = r#"
DROP INDEX IF EXISTS idx_agent_sessions_active;
CREATE UNIQUE INDEX IF NOT EXISTS idx_agent_sessions_active
    ON agent_sessions(room_id, agent_id,
                      COALESCE(thread_root_id, 0), COALESCE(executor_task_id, 0))
    WHERE status = 'active';
"#;

/// v45：待处理交互、决策结果与过期时间；`(run_id, request_id)` 唯一。
///
/// `status` 只允许从 `pending` 迁移到任一终态，条件更新保证先到者生效。
const V45_INTERACTIONS: &str = r#"
CREATE TABLE IF NOT EXISTS interactions (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id INTEGER NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  run_id INTEGER NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
  request_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  payload_json TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN
    ('pending','resolved','cancelled','expired','orphaned','abandoned')),
  decision_json TEXT,
  created_at INTEGER NOT NULL,
  resolved_at INTEGER,
  expires_at INTEGER NOT NULL,
  UNIQUE (run_id, request_id)
);
CREATE INDEX IF NOT EXISTS idx_interactions_room_status
  ON interactions (room_id, status, created_at);
"#;

/// v43：线程查询索引与会话唯一键。
///
/// `COALESCE(thread_root_id, 0)` 让主线会话（NULL）与线程会话（正数）在
/// 同一条部分唯一索引下各自唯一；`DROP INDEX IF EXISTS` 保证迁移可重放。
const V43_THREAD_INDEXES: &str = r#"
CREATE INDEX IF NOT EXISTS idx_messages_thread_root
    ON messages(room_id, thread_root_id, seq);

DROP INDEX IF EXISTS idx_agent_sessions_active;
CREATE UNIQUE INDEX idx_agent_sessions_active
    ON agent_sessions(room_id, agent_id, COALESCE(thread_root_id, 0))
    WHERE status = 'active';
"#;

/// v42：把旧 reply_mode 映射到 no_mention_mode，可重复执行。
/// 只提升仍为默认值且旧模式为 moderator 的行，重放不会覆盖新的 all。
const V42_BACKFILL_NO_MENTION_MODE: &str = r#"
UPDATE rooms SET no_mention_mode = 'moderator'
 WHERE no_mention_mode = 'mentioned' AND reply_mode = 'moderator';
"#;

/// v41：成员级例行任务。
const V41_AGENT_ROUTINES: &str = r#"
CREATE TABLE IF NOT EXISTS agent_routines (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id INTEGER NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    room_id INTEGER NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    cron TEXT NOT NULL,
    prompt TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    last_triggered_at INTEGER,
    last_status TEXT,
    last_error TEXT,
    next_run_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_agent_routines_due ON agent_routines(enabled, next_run_at);
"#;

/// v36：模型单价表；键为模型 id，金额是每百万 token 的美元 micros。
const V36_MODEL_PRICES: &str = r#"
CREATE TABLE IF NOT EXISTS model_prices (
    model_id TEXT PRIMARY KEY,
    price_per_million_micros INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
"#;

/// v35：发送幂等键的部分唯一索引；空键不参与唯一约束。
const V35_MESSAGE_IDEMPOTENCY: &str = r#"
CREATE UNIQUE INDEX IF NOT EXISTS idx_messages_room_idempotency
    ON messages(room_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;
"#;

/// v31：房间 webhook 与投递记录。
///
/// `token_hash` 唯一并只存 SHA-256；`webhook_deliveries` 的
/// `(webhook_id, delivery_id)` 唯一约束承担幂等占位。
const V31_ROOM_WEBHOOKS: &str = r#"
CREATE TABLE IF NOT EXISTS room_webhooks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    room_id INTEGER NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    token_hash TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    last_triggered_at INTEGER
);

CREATE INDEX IF NOT EXISTS idx_room_webhooks_room ON room_webhooks(room_id);

CREATE TABLE IF NOT EXISTS webhook_deliveries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    webhook_id INTEGER NOT NULL REFERENCES room_webhooks(id) ON DELETE CASCADE,
    delivery_id TEXT NOT NULL,
    task_id INTEGER,
    created_at INTEGER NOT NULL,
    UNIQUE(webhook_id, delivery_id)
);
"#;

/// v32：工作流运行与命名步骤。
///
/// `(run_id, name)` 唯一，运行重放时据此命已完成步骤；房间删除级联清理。
const V32_WORKFLOW_RUNS: &str = r#"
CREATE TABLE IF NOT EXISTS workflow_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    version INTEGER NOT NULL,
    script_hash TEXT NOT NULL,
    room_id INTEGER NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
    status TEXT NOT NULL,
    title TEXT,
    payload_json TEXT,
    result_json TEXT,
    error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    ended_at INTEGER
);

CREATE INDEX IF NOT EXISTS idx_workflow_runs_room ON workflow_runs(room_id, created_at);
CREATE INDEX IF NOT EXISTS idx_workflow_runs_status ON workflow_runs(status);

CREATE TABLE IF NOT EXISTS workflow_steps (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id INTEGER NOT NULL REFERENCES workflow_runs(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    status TEXT NOT NULL,
    input_json TEXT,
    result_json TEXT,
    error TEXT,
    started_at INTEGER NOT NULL,
    finished_at INTEGER
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_workflow_steps_run_name ON workflow_steps(run_id, name);
"#;

/// v33：工作流触发器。创建时固定工作流版本，凭据只存 SHA-256；
/// 投递表以 `(trigger_id, delivery_id)` 唯一约束承担幂等占位。
const V33_WORKFLOW_TRIGGERS: &str = r#"
CREATE TABLE IF NOT EXISTS workflow_triggers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    workflow_name TEXT NOT NULL,
    version INTEGER NOT NULL,
    room_id INTEGER NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    token_hash TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    last_triggered_at INTEGER
);

CREATE INDEX IF NOT EXISTS idx_workflow_triggers_room ON workflow_triggers(room_id);

CREATE TABLE IF NOT EXISTS workflow_trigger_deliveries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    trigger_id INTEGER NOT NULL REFERENCES workflow_triggers(id) ON DELETE CASCADE,
    delivery_id TEXT NOT NULL,
    run_id INTEGER,
    created_at INTEGER NOT NULL,
    UNIQUE(trigger_id, delivery_id)
);
"#;

/// v30：远程访问设备白名单。`token_hash` 唯一，scope 限定为三个已知级别。
const V30_REMOTE_DEVICES: &str = r#"
CREATE TABLE IF NOT EXISTS remote_devices (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    token_hash TEXT NOT NULL UNIQUE,
    scope TEXT NOT NULL CHECK (scope IN ('read_only', 'operable', 'full')),
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER,
    revoked_at INTEGER
);
"#;

/// v25：直聊反查索引；`IF NOT EXISTS` 保证与 AddColumn 一样可重放。
const V25_ROOM_MEMBERS_AGENT_INDEX: &str =
    "CREATE INDEX IF NOT EXISTS idx_room_members_agent ON room_members (agent_id);";

/// v24：模型供应商注册表（一期：供应商 CRUD + ACP env 注入桥接）。
///
/// `api_key` 本地明文存储，与 `custom_harnesses.env_json` 同一先例；
/// `models_json` 数组元素含高级属性（contextWindow/reasoningLevels/inputTypes）。
const V24_API_PROVIDERS: &str = r#"
CREATE TABLE IF NOT EXISTS api_providers (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  protocol TEXT NOT NULL CHECK (protocol IN ('anthropic', 'openai')),
  base_url TEXT NOT NULL,
  api_key TEXT NOT NULL DEFAULT '',
  enabled INTEGER NOT NULL DEFAULT 1,
  models_json TEXT NOT NULL DEFAULT '[]',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
"#;

/// v21：会话复用改为默认开启，并按会话状态初始化上下文水位。
///
/// - 新建/无 harness 会话从 0 开始，首次运行可 bootstrap 最近房间历史；
/// - 已有 harness 会话从房间当前最大消息 id 开始，避免重复投递。
const V21_CONTEXT_WATERMARK: &str = r#"
UPDATE room_members SET reuse_session = 1;

UPDATE agent_sessions
   SET last_context_message_id = CASE
         WHEN harness_session_id IS NULL THEN 0
         ELSE (
           SELECT COALESCE(MAX(id), 0)
             FROM messages
            WHERE messages.room_id = agent_sessions.room_id
         )
       END;
"#;

/// 按 `PRAGMA user_version` 推进迁移，返回迁移后的版本号。
pub async fn run_migrations(pool: &SqlitePool) -> AppResult<i64> {
    let current: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(pool)
        .await?;

    for migration in MIGRATIONS.iter().filter(|item| item.version > current) {
        let mut tx = pool.begin().await?;
        for step in migration.steps {
            apply_step(&mut tx, step).await?;
        }
        sqlx::raw_sql(&format!("PRAGMA user_version = {};", migration.version))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }

    Ok(sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(pool)
        .await?)
}

async fn apply_step(tx: &mut Transaction<'_, Sqlite>, step: &Step) -> AppResult<()> {
    match step {
        Step::Sql(sql) => {
            sqlx::raw_sql(sql).execute(&mut **tx).await?;
        }
        Step::AddColumn {
            table,
            column,
            definition,
        } => {
            let rows = sqlx::query(&format!("PRAGMA table_info({table})"))
                .fetch_all(&mut **tx)
                .await?;
            let exists = rows
                .iter()
                .any(|row| row.get::<String, _>("name") == *column);
            if !exists {
                sqlx::raw_sql(&format!(
                    "ALTER TABLE {table} ADD COLUMN {column} {definition};"
                ))
                .execute(&mut **tx)
                .await?;
            }
        }
        Step::BackfillTaskIds => {
            sqlx::raw_sql(BACKFILL_TASK_IDS).execute(&mut **tx).await?;
        }
    }
    Ok(())
}

const V1: &str = r#"
CREATE TABLE IF NOT EXISTS agents (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  persona TEXT NOT NULL,
  harness TEXT NOT NULL,
  model_config_json TEXT,
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS rooms (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  workspace_dir TEXT NOT NULL,
  moderator_agent_id INTEGER,
  created_at INTEGER NOT NULL,
  FOREIGN KEY (moderator_agent_id) REFERENCES agents (id)
);

CREATE TABLE IF NOT EXISTS room_members (
  room_id INTEGER NOT NULL,
  agent_id INTEGER NOT NULL,
  PRIMARY KEY (room_id, agent_id),
  FOREIGN KEY (room_id) REFERENCES rooms (id),
  FOREIGN KEY (agent_id) REFERENCES agents (id)
);

CREATE TABLE IF NOT EXISTS messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  sender_type TEXT NOT NULL CHECK (sender_type IN ('user', 'agent', 'system')),
  sender_agent_id INTEGER,
  status TEXT NOT NULL CHECK (status IN ('final', 'streaming', 'failed')),
  content TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  FOREIGN KEY (room_id) REFERENCES rooms (id),
  FOREIGN KEY (sender_agent_id) REFERENCES agents (id)
);

CREATE TABLE IF NOT EXISTS tasks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id INTEGER NOT NULL,
  title TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  FOREIGN KEY (room_id) REFERENCES rooms (id)
);

CREATE TABLE IF NOT EXISTS task_events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id INTEGER NOT NULL,
  type TEXT NOT NULL,
  payload_json TEXT,
  created_at INTEGER NOT NULL,
  FOREIGN KEY (task_id) REFERENCES tasks (id)
);

CREATE TABLE IF NOT EXISTS agent_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id INTEGER NOT NULL,
  agent_id INTEGER NOT NULL,
  task_id INTEGER,
  status TEXT NOT NULL,
  prompt TEXT NOT NULL,
  result TEXT,
  error TEXT,
  created_at INTEGER NOT NULL,
  finished_at INTEGER,
  FOREIGN KEY (room_id) REFERENCES rooms (id),
  FOREIGN KEY (agent_id) REFERENCES agents (id),
  FOREIGN KEY (task_id) REFERENCES tasks (id)
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_messages_room_seq
  ON messages (room_id, seq);
CREATE INDEX IF NOT EXISTS idx_task_events_task_id
  ON task_events (task_id);
CREATE INDEX IF NOT EXISTS idx_agent_runs_room_id
  ON agent_runs (room_id);
CREATE INDEX IF NOT EXISTS idx_agent_runs_task_id
  ON agent_runs (task_id);
"#;

const V2: &str = r#"
ALTER TABLE messages ADD COLUMN task_id INTEGER REFERENCES tasks (id);

CREATE INDEX IF NOT EXISTS idx_messages_task_id
  ON messages (task_id);
"#;

const V4_INDEX: &str = r#"
CREATE UNIQUE INDEX IF NOT EXISTS idx_agents_builtin_role
  ON agents (builtin_role)
  WHERE builtin_role IS NOT NULL;
"#;

const V5_TABLES: &str = r#"
CREATE TABLE IF NOT EXISTS discussions (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id INTEGER NOT NULL,
  topic TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('running', 'completed', 'stopped', 'failed')),
  current_round INTEGER NOT NULL,
  max_rounds INTEGER NOT NULL,
  stop_reason TEXT,
  summary TEXT,
  created_by_agent_id INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  FOREIGN KEY (room_id) REFERENCES rooms (id),
  FOREIGN KEY (created_by_agent_id) REFERENCES agents (id)
);

CREATE TABLE IF NOT EXISTS discussion_participants (
  discussion_id INTEGER NOT NULL,
  agent_id INTEGER NOT NULL,
  position INTEGER NOT NULL,
  PRIMARY KEY (discussion_id, agent_id),
  UNIQUE (discussion_id, position),
  FOREIGN KEY (discussion_id) REFERENCES discussions (id),
  FOREIGN KEY (agent_id) REFERENCES agents (id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_discussions_room_id
  ON discussions (room_id, id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_discussions_running_room
  ON discussions (room_id)
  WHERE status = 'running';
CREATE INDEX IF NOT EXISTS idx_discussion_participants_agent
  ON discussion_participants (agent_id);
"#;

const V5_MESSAGE_INDEX: &str = r#"
CREATE INDEX IF NOT EXISTS idx_messages_discussion_id
  ON messages (discussion_id, seq);
"#;

const V7_TABLES: &str = r#"
CREATE TABLE IF NOT EXISTS collaboration_batches (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id INTEGER NOT NULL,
  moderator_agent_id INTEGER NOT NULL,
  user_message_id INTEGER NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('running', 'completed', 'stopped', 'failed')),
  current_round INTEGER NOT NULL,
  max_rounds INTEGER NOT NULL,
  stop_reason TEXT,
  stop_requested INTEGER NOT NULL DEFAULT 0,
  summary TEXT,
  review_run_id INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  FOREIGN KEY (room_id) REFERENCES rooms (id),
  FOREIGN KEY (moderator_agent_id) REFERENCES agents (id),
  FOREIGN KEY (user_message_id) REFERENCES messages (id)
);

CREATE TABLE IF NOT EXISTS collaboration_assignments (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  batch_id INTEGER NOT NULL,
  round INTEGER NOT NULL,
  agent_id INTEGER NOT NULL,
  instruction TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'succeeded', 'failed', 'skipped')),
  run_id INTEGER,
  message_id INTEGER,
  error TEXT,
  created_at INTEGER NOT NULL,
  finished_at INTEGER,
  FOREIGN KEY (batch_id) REFERENCES collaboration_batches (id),
  FOREIGN KEY (agent_id) REFERENCES agents (id),
  FOREIGN KEY (run_id) REFERENCES agent_runs (id),
  FOREIGN KEY (message_id) REFERENCES messages (id)
);

CREATE INDEX IF NOT EXISTS idx_collaboration_batches_room
  ON collaboration_batches (room_id, id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_collaboration_batches_running_room
  ON collaboration_batches (room_id)
  WHERE status = 'running';
CREATE INDEX IF NOT EXISTS idx_collaboration_assignments_batch
  ON collaboration_assignments (batch_id, round, id);
"#;

const V7_MESSAGE_INDEX: &str = r#"
CREATE INDEX IF NOT EXISTS idx_messages_collaboration_batch
  ON messages (collaboration_batch_id, seq);
"#;

const V8_INDEX: &str = r#"
CREATE INDEX IF NOT EXISTS idx_messages_run_id
  ON messages (run_id, seq);
"#;

const V9_TABLES: &str = r#"
CREATE TABLE IF NOT EXISTS agent_sessions (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id INTEGER NOT NULL,
  agent_id INTEGER NOT NULL,
  harness TEXT NOT NULL,
  harness_session_id TEXT,
  status TEXT NOT NULL DEFAULT 'active'
    CHECK (status IN ('active', 'archived')),
  storage_dir TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  last_used_at INTEGER,
  last_run_id INTEGER,
  FOREIGN KEY (room_id) REFERENCES rooms (id),
  FOREIGN KEY (agent_id) REFERENCES agents (id)
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_agent_sessions_active
  ON agent_sessions (room_id, agent_id)
  WHERE status = 'active';
CREATE INDEX IF NOT EXISTS idx_agent_sessions_room
  ON agent_sessions (room_id, id);
"#;

/// v12：自定义 ACP harness 注册表。
const V12_TABLES: &str = r#"
CREATE TABLE IF NOT EXISTS custom_harnesses (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  command TEXT NOT NULL,
  args_json TEXT NOT NULL DEFAULT '[]',
  env_json TEXT NOT NULL DEFAULT '[]',
  created_at INTEGER NOT NULL
);
"#;

/// v15：消息附件元数据。
const V15_ATTACHMENTS: &str = r#"
CREATE TABLE IF NOT EXISTS message_attachments (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE,
  message_id INTEGER REFERENCES messages (id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  mime_type TEXT NOT NULL,
  size INTEGER NOT NULL,
  storage_path TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_message_attachments_room
  ON message_attachments (room_id, message_id);
"#;

/// v17：消息回复引用与表情反应。
const V17_REACTIONS: &str = r#"
CREATE TABLE IF NOT EXISTS message_reactions (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  message_id INTEGER NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
  emoji TEXT NOT NULL,
  actor TEXT NOT NULL DEFAULT 'user',
  created_at INTEGER NOT NULL,
  UNIQUE (message_id, actor, emoji)
);
CREATE INDEX IF NOT EXISTS idx_message_reactions_message_id
  ON message_reactions (message_id);
"#;

/// v18：房间队列持久化。只存尚未开跑的任务；开跑或取消时删除行。
const V18_QUEUE_JOBS: &str = r#"
CREATE TABLE IF NOT EXISTS room_queue_jobs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE,
  agent_id INTEGER NOT NULL REFERENCES agents (id) ON DELETE CASCADE,
  label TEXT NOT NULL,
  kind TEXT NOT NULL,
  instruction TEXT NOT NULL,
  moderator_trigger_message_id INTEGER,
  enqueued_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_room_queue_jobs_room
  ON room_queue_jobs (room_id, id);
"#;

/// v13：应用级设置键值表。
const V13_SETTINGS: &str = r#"
CREATE TABLE IF NOT EXISTS app_settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);
"#;

/// v11：把单工作目录回填进 `workspace_dirs` JSON 数组。
const BACKFILL_WORKSPACE_DIRS: &str = r#"
UPDATE rooms
   SET workspace_dirs = json_array(workspace_dir)
 WHERE workspace_dirs IS NULL OR workspace_dirs = '';
"#;

/// 回填 v2 之前消息的 `task_id`。
///
/// 只处理可确定性归属的消息：agent 消息在运行时间窗口内恰好只有 1 条
/// 关联任务的运行；system 消息同房间内恰好只有 1 个任务在前后 1 秒内
/// 发生 `status_changed`。无法唯一确定时保持 NULL，不做启发式猜测。
const BACKFILL_TASK_IDS: &str = r#"
UPDATE messages
   SET task_id = (
     SELECT r.task_id
       FROM agent_runs AS r
      WHERE r.room_id = messages.room_id
        AND r.agent_id = messages.sender_agent_id
        AND r.task_id IS NOT NULL
        AND messages.created_at BETWEEN r.created_at
            AND COALESCE(r.finished_at, r.created_at + 60000)
   )
 WHERE messages.task_id IS NULL
   AND messages.sender_type = 'agent'
   AND messages.sender_agent_id IS NOT NULL
   AND (
     SELECT COUNT(*)
       FROM agent_runs AS r
      WHERE r.room_id = messages.room_id
        AND r.agent_id = messages.sender_agent_id
        AND r.task_id IS NOT NULL
        AND messages.created_at BETWEEN r.created_at
            AND COALESCE(r.finished_at, r.created_at + 60000)
   ) = 1;

UPDATE messages
   SET task_id = (
     SELECT MIN(e.task_id)
       FROM task_events AS e
       JOIN tasks AS t ON t.id = e.task_id
      WHERE t.room_id = messages.room_id
        AND e.type = 'status_changed'
        AND ABS(e.created_at - messages.created_at) <= 1000
   )
 WHERE messages.task_id IS NULL
   AND messages.sender_type = 'system'
   AND (
     SELECT COUNT(DISTINCT e.task_id)
       FROM task_events AS e
       JOIN tasks AS t ON t.id = e.task_id
      WHERE t.room_id = messages.room_id
        AND e.type = 'status_changed'
        AND ABS(e.created_at - messages.created_at) <= 1000
   ) = 1;
"#;

/// v46：每个房间每个主体的读位；主键覆盖按房间查询。
///
/// `last_read_message_id` 是未读判断的权威水位，`last_read_seq` 仅供展示与
/// 兼容；历史清理导致 seq 复用时仍以消息 id 判断。
const V46_ROOM_READ_STATE: &str = r#"
CREATE TABLE IF NOT EXISTS room_read_state (
  room_id INTEGER NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  principal TEXT NOT NULL,
  last_read_seq INTEGER NOT NULL,
  last_read_message_id INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (room_id, principal)
);
"#;

/// v47：收件箱覆盖状态；done 隐藏源项，snoozed 到期后自动回原分区。
const V47_INBOX_STATE: &str = r#"
CREATE TABLE IF NOT EXISTS inbox_state (
  item_key TEXT PRIMARY KEY,
  status TEXT NOT NULL CHECK (status IN ('done','snoozed')),
  snoozed_until INTEGER,
  updated_at INTEGER NOT NULL
);
"#;

/// v49：FTS5 全文索引与同步触发器。
///
/// 消息/任务用 external content 表，触发器在 INSERT/DELETE/UPDATE 时增量
/// 维护；会话表没有可检索正文，索引房间名、智能体名、harness 与会话 ID，
/// 房间/智能体改名时整批重建对应会话行。迁移末尾对已有数据回填。
const V49_SEARCH: &str = r#"
CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
  content,
  content='messages',
  content_rowid='id',
  tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS messages_fts_ai AFTER INSERT ON messages BEGIN
  INSERT INTO messages_fts(rowid, content) VALUES (new.id, new.content);
END;

CREATE TRIGGER IF NOT EXISTS messages_fts_ad AFTER DELETE ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, content)
  VALUES ('delete', old.id, old.content);
END;

CREATE TRIGGER IF NOT EXISTS messages_fts_au AFTER UPDATE OF content ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, content)
  VALUES ('delete', old.id, old.content);
  INSERT INTO messages_fts(rowid, content) VALUES (new.id, new.content);
END;

INSERT INTO messages_fts(messages_fts) VALUES ('rebuild');

CREATE VIRTUAL TABLE IF NOT EXISTS tasks_fts USING fts5(
  title,
  description,
  content='tasks',
  content_rowid='id',
  tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS tasks_fts_ai AFTER INSERT ON tasks BEGIN
  INSERT INTO tasks_fts(rowid, title, description)
  VALUES (new.id, new.title, new.description);
END;

CREATE TRIGGER IF NOT EXISTS tasks_fts_ad AFTER DELETE ON tasks BEGIN
  INSERT INTO tasks_fts(tasks_fts, rowid, title, description)
  VALUES ('delete', old.id, old.title, old.description);
END;

CREATE TRIGGER IF NOT EXISTS tasks_fts_au AFTER UPDATE OF title, description ON tasks BEGIN
  INSERT INTO tasks_fts(tasks_fts, rowid, title, description)
  VALUES ('delete', old.id, old.title, old.description);
  INSERT INTO tasks_fts(rowid, title, description)
  VALUES (new.id, new.title, new.description);
END;

INSERT INTO tasks_fts(tasks_fts) VALUES ('rebuild');

CREATE VIRTUAL TABLE IF NOT EXISTS sessions_fts USING fts5(
  room_name,
  agent_name,
  harness,
  harness_session_id,
  tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS sessions_fts_ai AFTER INSERT ON agent_sessions BEGIN
  INSERT INTO sessions_fts(rowid, room_name, agent_name, harness, harness_session_id)
  VALUES (
    new.id,
    COALESCE((SELECT name FROM rooms WHERE id = new.room_id), ''),
    COALESCE((SELECT name FROM agents WHERE id = new.agent_id), ''),
    new.harness,
    COALESCE(new.harness_session_id, '')
  );
END;

CREATE TRIGGER IF NOT EXISTS sessions_fts_ad AFTER DELETE ON agent_sessions BEGIN
  DELETE FROM sessions_fts WHERE rowid = old.id;
END;

CREATE TRIGGER IF NOT EXISTS sessions_fts_au
AFTER UPDATE OF room_id, agent_id, harness, harness_session_id ON agent_sessions BEGIN
  DELETE FROM sessions_fts WHERE rowid = old.id;
  INSERT INTO sessions_fts(rowid, room_name, agent_name, harness, harness_session_id)
  VALUES (
    new.id,
    COALESCE((SELECT name FROM rooms WHERE id = new.room_id), ''),
    COALESCE((SELECT name FROM agents WHERE id = new.agent_id), ''),
    new.harness,
    COALESCE(new.harness_session_id, '')
  );
END;

CREATE TRIGGER IF NOT EXISTS rooms_sessions_fts_au AFTER UPDATE OF name ON rooms BEGIN
  DELETE FROM sessions_fts
   WHERE rowid IN (SELECT id FROM agent_sessions WHERE room_id = new.id);
  INSERT INTO sessions_fts(rowid, room_name, agent_name, harness, harness_session_id)
  SELECT
    s.id,
    new.name,
    COALESCE((SELECT name FROM agents WHERE id = s.agent_id), ''),
    s.harness,
    COALESCE(s.harness_session_id, '')
  FROM agent_sessions AS s
  WHERE s.room_id = new.id;
END;

CREATE TRIGGER IF NOT EXISTS agents_sessions_fts_au AFTER UPDATE OF name ON agents BEGIN
  DELETE FROM sessions_fts
   WHERE rowid IN (SELECT id FROM agent_sessions WHERE agent_id = new.id);
  INSERT INTO sessions_fts(rowid, room_name, agent_name, harness, harness_session_id)
  SELECT
    s.id,
    COALESCE((SELECT name FROM rooms WHERE id = s.room_id), ''),
    new.name,
    s.harness,
    COALESCE(s.harness_session_id, '')
  FROM agent_sessions AS s
  WHERE s.agent_id = new.id;
END;

DELETE FROM sessions_fts;
INSERT INTO sessions_fts(rowid, room_name, agent_name, harness, harness_session_id)
SELECT
  s.id,
  COALESCE(r.name, ''),
  COALESCE(a.name, ''),
  s.harness,
  COALESCE(s.harness_session_id, '')
FROM agent_sessions AS s
LEFT JOIN rooms AS r ON r.id = s.room_id
LEFT JOIN agents AS a ON a.id = s.agent_id;
"#;

/// v50：运行活动持久化。
///
/// `(run_id, seq)` 是主键：同一运行内 `seq` 由内存注册表递增，重复写入时覆盖；
/// 运行删除级联清空活动，`at` 索引服务保留期清理。
const V50_RUN_ACTIVITIES: &str = r#"
CREATE TABLE IF NOT EXISTS run_activities (
  run_id INTEGER NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  kind TEXT NOT NULL,
  title TEXT NOT NULL,
  detail TEXT,
  at INTEGER NOT NULL,
  PRIMARY KEY (run_id, seq)
);

CREATE INDEX IF NOT EXISTS idx_run_activities_at ON run_activities (at);
"#;

/// v51：消息删除审计。
///
/// 软删时正文从 `messages` 清空并复制到本表，保留最近一次删除的原文；
/// 恢复取 `(message_id, id DESC)` 的首条回填，消息删除级联清理审计。
const V51_MESSAGE_DELETIONS: &str = r#"
CREATE TABLE IF NOT EXISTS message_deletions (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  room_id INTEGER NOT NULL,
  content TEXT NOT NULL,
  deleted_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_message_deletions_message
  ON message_deletions (message_id, id);
"#;

/// v53：受控记忆条目。
///
/// 只追加、软撤销：`revoked_at` 非空的行保留作审计，不再参与 prompt 组合；
/// 索引按智能体与写入顺序服务列表与组合读取。
const V53_AGENT_MEMORY_ENTRIES: &str = r#"
CREATE TABLE IF NOT EXISTS agent_memory_entries (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  agent_id INTEGER NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
  content TEXT NOT NULL,
  source TEXT NOT NULL,
  run_id INTEGER,
  created_by TEXT,
  created_at INTEGER NOT NULL,
  revoked_at INTEGER,
  revoke_reason TEXT
);

CREATE INDEX IF NOT EXISTS idx_agent_memory_entries_agent
  ON agent_memory_entries (agent_id, id);
"#;

/// v55：执行器运行汇报。
///
/// 只追加不改写：同一运行可多次汇报，读取方按 `created_at, id` 取最新；
/// 运行删除级联清理，任务删除后报告仍保留（`task_id` 置空）。
const V55_RUN_REPORTS: &str = r#"
CREATE TABLE IF NOT EXISTS run_reports (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  run_id INTEGER NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
  task_id INTEGER REFERENCES tasks(id) ON DELETE SET NULL,
  state TEXT NOT NULL,
  summary TEXT NOT NULL,
  detail_json TEXT,
  created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_run_reports_task ON run_reports (task_id, created_at);
CREATE INDEX IF NOT EXISTS idx_run_reports_run ON run_reports (run_id, created_at);
"#;

/// v56：任务订阅话题。
///
/// 话题内的人类发言会自动交付给已订阅任务的执行器；解绑直接删行。
/// `thread_root_id` 指向同房间的根消息，房间一致性由服务层校验。
const V56_TASK_THREAD_SUBSCRIPTIONS: &str = r#"
CREATE TABLE IF NOT EXISTS task_thread_subscriptions (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  thread_root_id INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  UNIQUE(task_id, thread_root_id)
);

CREATE INDEX IF NOT EXISTS idx_task_thread_subscriptions_thread
  ON task_thread_subscriptions(thread_root_id);
"#;

/// v57：外部来源、触发与候选。
///
/// 触发以 `(source_id, external_id)` 唯一保证轮询幂等；候选以 `trigger_id`
/// 唯一保证同一触发只产生一条候选。任务来源字段用于评论回流与审计。
const V57_SOURCES: &str = r#"
CREATE TABLE IF NOT EXISTS sources (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id INTEGER NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('github')),
  name TEXT NOT NULL,
  config_json TEXT NOT NULL DEFAULT '{}',
  mode TEXT NOT NULL DEFAULT 'observe' CHECK (mode IN ('off','observe','auto')),
  rules_text TEXT NOT NULL DEFAULT '',
  state_json TEXT NOT NULL DEFAULT '{}',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_sources_room ON sources (room_id, id);

CREATE TABLE IF NOT EXISTS source_triggers (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
  external_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  actor TEXT NOT NULL DEFAULT '',
  title TEXT NOT NULL DEFAULT '',
  body TEXT NOT NULL DEFAULT '',
  url TEXT NOT NULL DEFAULT '',
  payload_json TEXT NOT NULL DEFAULT '{}',
  disposition TEXT NOT NULL CHECK (disposition IN ('ignored','candidate','accepted')),
  created_at INTEGER NOT NULL,
  UNIQUE (source_id, external_id)
);

CREATE INDEX IF NOT EXISTS idx_source_triggers_source
  ON source_triggers (source_id, id);

CREATE TABLE IF NOT EXISTS intake_candidates (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
  trigger_id INTEGER NOT NULL REFERENCES source_triggers(id) ON DELETE CASCADE,
  room_id INTEGER NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','accepted','ignored')),
  task_id INTEGER REFERENCES tasks(id) ON DELETE SET NULL,
  title TEXT NOT NULL,
  summary TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  decided_at INTEGER,
  UNIQUE (trigger_id)
);

CREATE INDEX IF NOT EXISTS idx_intake_candidates_room
  ON intake_candidates (room_id, status, id);

CREATE INDEX IF NOT EXISTS idx_tasks_source
  ON tasks (room_id, source_kind, source_ref);
"#;

/// v58：终态回调投递。
///
/// 触发配置存 URL 与签名密钥；投递记录保留载荷与重试状态，状态机为
/// `pending → sent | failed`，`(status, next_at)` 索引驱动后台重试。
const V58_CALLBACK_DELIVERIES: &str = r#"
CREATE TABLE IF NOT EXISTS callback_deliveries (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id INTEGER NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  hook_kind TEXT NOT NULL CHECK (hook_kind IN ('webhook','workflow_trigger')),
  hook_id INTEGER NOT NULL,
  target_kind TEXT NOT NULL CHECK (target_kind IN ('task','workflow_run')),
  target_id INTEGER NOT NULL,
  url TEXT NOT NULL,
  secret TEXT NOT NULL,
  payload_json TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','sent','failed')),
  attempts INTEGER NOT NULL DEFAULT 0,
  next_at INTEGER NOT NULL,
  last_error TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_callback_deliveries_due
  ON callback_deliveries (status, next_at);
CREATE INDEX IF NOT EXISTS idx_callback_deliveries_room
  ON callback_deliveries (room_id, id);
"#;
