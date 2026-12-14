//! 运行控制面：执行器结构化汇报，并把关键状态联动到任务与广播。

use std::sync::Arc;

use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::event::RoomEvent;
use crate::domain::now_ms;
use crate::domain::run::{RunReport, RunReportState, RunStatus};
use crate::domain::task::TaskStatus;
use crate::error::{AppError, AppResult};
use crate::services::chat::BroadcastFn;
use crate::services::tasks::{is_allowed_transition, TaskService};
use crate::services::{parse_id, require_body};
use crate::store::{RunStore, TaskStore};

pub struct RunReportServiceOptions {
    pub db: Db,
    pub runs: RunStore,
    pub tasks: TaskStore,
    pub task_service: Arc<TaskService>,
    pub broadcast: BroadcastFn,
}

pub struct RunReportService {
    db: Db,
    runs: RunStore,
    tasks: TaskStore,
    task_service: Arc<TaskService>,
    broadcast: BroadcastFn,
}

impl RunReportService {
    pub fn new(options: RunReportServiceOptions) -> Self {
        Self {
            db: options.db,
            runs: options.runs,
            tasks: options.tasks,
            task_service: options.task_service,
            broadcast: options.broadcast,
        }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// 记录一次执行器汇报；任务联动按最新状态收敛，不可迁移时只记录。
    pub async fn report(&self, raw_run_id: &str, body: Value) -> AppResult<RunReport> {
        let run_id = parse_id(raw_run_id)?;
        let body = require_body(body)?;
        let state = body
            .get("state")
            .and_then(Value::as_str)
            .and_then(RunReportState::parse)
            .ok_or_else(|| {
                AppError::validation(format!(
                    "state 必须是 {} 之一",
                    RunReportState::ALL
                        .map(RunReportState::as_str)
                        .join(" | ")
                ))
            })?;
        let summary = body
            .get("summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| state.as_str().to_string());
        let detail = body.get("detail").cloned().filter(|value| !value.is_null());

        let run = self
            .runs
            .get_by_id(run_id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("运行不存在：{run_id}")))?;
        if run.status != RunStatus::Running {
            return Err(AppError::constraint(format!(
                "运行已结束（{}），不能再汇报",
                run.status.as_str()
            )));
        }

        let created_at = now_ms();
        let detail_json = detail
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let id = sqlx::query(
            "INSERT INTO run_reports
               (run_id, task_id, state, summary, detail_json, created_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(run_id)
        .bind(run.task_id)
        .bind(state.as_str())
        .bind(&summary)
        .bind(detail_json)
        .bind(created_at)
        .execute(self.pool())
        .await?
        .last_insert_rowid();

        let report = RunReport {
            id,
            run_id,
            task_id: run.task_id,
            state,
            summary,
            detail,
            created_at,
        };

        if let Some(task_id) = report.task_id {
            self.append_task_event(task_id, &report).await?;
            self.apply_task_effect(task_id, state).await;
        }
        (self.broadcast)(
            run.room_id,
            &RoomEvent::RunReport {
                room_id: run.room_id,
                report: report.clone(),
            },
        );
        Ok(report)
    }

    async fn append_task_event(&self, task_id: i64, report: &RunReport) -> AppResult<()> {
        let payload = json!({
            "runId": report.run_id,
            "state": report.state.as_str(),
            "summary": report.summary,
        });
        self.tasks
            .append_event(task_id, "report", payload.as_object())
            .await?;
        Ok(())
    }

    /// 汇报到任务状态的收敛：ready→review、blocked/failed→blocked、
    /// dropped→done（仅 review 态）。并发下不可迁移时只告警，不回滚报告。
    async fn apply_task_effect(&self, task_id: i64, state: RunReportState) {
        let task = match self.tasks.get_by_id(task_id).await {
            Ok(Some(task)) => task,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(task_id, %error, "读取任务失败，跳过汇报联动");
                return;
            }
        };
        let target = match state {
            RunReportState::Ready => (task.status == TaskStatus::InProgress)
                .then_some(TaskStatus::Review),
            RunReportState::Blocked | RunReportState::Failed => {
                matches!(task.status, TaskStatus::InProgress | TaskStatus::Review)
                    .then_some(TaskStatus::Blocked)
            }
            RunReportState::Dropped => {
                (task.status == TaskStatus::Review).then_some(TaskStatus::Done)
            }
            RunReportState::Progress | RunReportState::Waiting => None,
        };
        let Some(target) = target else {
            return;
        };
        if !is_allowed_transition(task.status, target) {
            return;
        }
        if let Err(error) = self
            .task_service
            .transition(
                &task_id.to_string(),
                json!({ "status": target.as_str() }),
            )
            .await
        {
            tracing::warn!(
                task_id,
                from = task.status.as_str(),
                to = target.as_str(),
                %error,
                "汇报联动任务状态失败"
            );
        }
    }
}
