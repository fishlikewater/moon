//! 成员级例行任务调度：扫描到期任务并向直聊投递例行指令。
//!
//! 同一到期点先原子推进 `next_run_at` 再触发，保证重复 tick 不会重复执行；
//! 暂停成员、直聊忙与投递异常只记录结果并顺延，不删除任务。

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use crate::domain::agent::AgentStatus;
use crate::domain::now_ms;
use crate::domain::routine::{local_offset, CronSchedule};
use crate::domain::routine::AgentRoutineStatus;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::services::chat::ChatService;
use crate::store::routines::RoutineStore;
use crate::store::AgentStore;

/// 单轮最多处理的到期任务数；其余留到下一轮，避免长时间占用调度。
const DUE_BATCH: i64 = 50;

/// cron 异常时的安全重试间隔：一天后再次尝试，避免同一行每轮热循环。
const INVALID_CRON_RETRY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RoutineTickReport {
    pub triggered: Vec<i64>,
    pub skipped: Vec<i64>,
    pub failed: Vec<i64>,
}

pub struct RoutineScheduler {
    routines: RoutineStore,
    agents: AgentStore,
    chat: Arc<ChatService>,
}

impl RoutineScheduler {
    pub fn new(routines: RoutineStore, agents: AgentStore, chat: Arc<ChatService>) -> Self {
        Self {
            routines,
            agents,
            chat,
        }
    }

    pub async fn tick(&self, now_ms: i64) -> AppResult<RoutineTickReport> {
        let due = self.routines.list_due(now_ms, DUE_BATCH).await?;
        let offset = local_offset();
        let mut report = RoutineTickReport::default();

        for routine in due {
            let triggered_at = routine.next_run_at;
            // cron 由 API 校验；库内异常时也不能让同一行每轮热循环。
            let next_run_at = match CronSchedule::parse(&routine.cron)
                .ok()
                .and_then(|cron| cron.next_after(now_ms, offset))
            {
                Some(next) => next,
                None => {
                    if self
                        .routines
                        .claim(routine.id, triggered_at, now_ms + INVALID_CRON_RETRY_MS)
                        .await?
                    {
                        self.routines
                            .record_outcome(
                                routine.id,
                                triggered_at,
                                AgentRoutineStatus::Failed,
                                Some("cron 无法计算下一次触发时间"),
                            )
                            .await?;
                        report.failed.push(routine.id);
                    }
                    continue;
                }
            };

            if !self
                .routines
                .claim(routine.id, triggered_at, next_run_at)
                .await?
            {
                // 另一轮 tick 已先推进同一到期点。
                continue;
            }

            let Some(agent) = self.agents.get_by_id(routine.agent_id).await? else {
                self.routines
                    .record_outcome(
                        routine.id,
                        triggered_at,
                        AgentRoutineStatus::SkippedPaused,
                        Some("智能体不存在"),
                    )
                    .await?;
                report.skipped.push(routine.id);
                continue;
            };

            if agent.status == AgentStatus::Paused {
                self.routines
                    .record_outcome(
                        routine.id,
                        triggered_at,
                        AgentRoutineStatus::SkippedPaused,
                        Some("智能体已暂停"),
                    )
                    .await?;
                report.skipped.push(routine.id);
                continue;
            }

            if self.chat.is_room_busy(routine.room_id) {
                self.routines
                    .record_outcome(
                        routine.id,
                        triggered_at,
                        AgentRoutineStatus::SkippedBusy,
                        Some("直聊仍有排队或运行中的任务"),
                    )
                    .await?;
                report.skipped.push(routine.id);
                continue;
            }

            let content = format!("【例行任务：{}】\n{}", routine.name, routine.prompt);
            let idempotency_key = format!("routine:{}:{}", routine.id, triggered_at);
            match self
                .chat
                .handle_user_message(
                    &routine.room_id.to_string(),
                    json!({
                        "content": content,
                        "idempotencyKey": idempotency_key,
                    }),
                )
                .await
            {
                Ok(_) => {
                    self.routines
                        .record_outcome(
                            routine.id,
                            triggered_at,
                            AgentRoutineStatus::Triggered,
                            None,
                        )
                        .await?;
                    report.triggered.push(routine.id);
                }
                Err(error) => {
                    let status = dispatch_failure_status(&error);
                    let paused = status == AgentRoutineStatus::SkippedPaused;
                    self.routines
                        .record_outcome(
                            routine.id,
                            triggered_at,
                            status,
                            Some(&error.message),
                        )
                        .await?;
                    if paused {
                        report.skipped.push(routine.id);
                    } else {
                        report.failed.push(routine.id);
                    }
                }
            }
        }

        Ok(report)
    }
}

fn dispatch_failure_status(error: &AppError) -> AgentRoutineStatus {
    // 调度快照与 handle_user_message 重读之间成员可能刚暂停；这属于跳过，
    // 其他 constraint（如消息负载冲突）仍是投递失败。
    if error.code == ErrorCode::ConstraintViolation && error.message.contains("智能体已暂停") {
        AgentRoutineStatus::SkippedPaused
    } else {
        AgentRoutineStatus::Failed
    }
}

/// 生产启动循环：与任务调度共用首轮延迟与错过周期跳过的语义。
pub fn spawn_routine_loop(scheduler: Arc<RoutineScheduler>, period: Duration) {
    crate::services::task_scheduler::spawn_periodic(period, move || {
        let scheduler = scheduler.clone();
        async move {
            match scheduler.tick(now_ms()).await {
                Ok(report)
                    if !report.triggered.is_empty() || !report.failed.is_empty() =>
                {
                    tracing::info!(
                        triggered = report.triggered.len(),
                        skipped = report.skipped.len(),
                        failed = report.failed.len(),
                        "routine scheduler tick"
                    );
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "routine scheduler tick failed"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_constraint_is_skip_and_other_errors_are_failed() {
        assert_eq!(
            dispatch_failure_status(&AppError::constraint("智能体已暂停，恢复后再发送消息")),
            AgentRoutineStatus::SkippedPaused
        );
        assert_eq!(
            dispatch_failure_status(&AppError::constraint(
                "idempotencyKey 已用于另一条不同的消息"
            )),
            AgentRoutineStatus::Failed
        );
        assert_eq!(
            dispatch_failure_status(&AppError::not_found("房间不存在：9999")),
            AgentRoutineStatus::Failed
        );
    }
}
