//! 工作流运行生命周期：启动、执行、恢复、取消与重启清理。
//!
//! 运行在 tokio 任务中异步执行，脚本本身在 `spawn_blocking` 线程内同步运行；
//! `agent` 原语复用 `ChatService::run_agent_queued` 的房间串行队列。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::runtime::Handle;

use crate::domain::run::RunStatus;
use crate::domain::workflow::{
    NewWorkflowRun, WorkflowDefinition, WorkflowRun, WorkflowRunDetail, WorkflowRunStatus,
};
use crate::error::{AppError, AppResult};
use crate::services::chat::{ChatService, RunAgentOptions};
use crate::services::parse_id_label;
use crate::services::workflow_runtime::{
    AgentCall, Execution, ExecutionStatus, LoadedScript, WorkflowRuntime,
};
use crate::store::agents::AgentStore;
use crate::store::rooms::RoomStore;
use crate::store::workflows::WorkflowStore;

const DEFAULT_RUN_LIMIT: i64 = 50;
const MAX_RUN_LIMIT: i64 = 100;

pub struct WorkflowService {
    runtime: WorkflowRuntime,
    store: WorkflowStore,
    chat: Arc<ChatService>,
    agents: AgentStore,
    rooms: RoomStore,
    /// 本进程正在执行的 run；重复 resume 在这里被拒绝。
    active: Mutex<HashSet<i64>>,
    /// 运行中的协作式取消标志。
    cancels: Mutex<HashMap<i64, Arc<AtomicBool>>>,
}

impl WorkflowService {
    pub fn new(
        runtime: WorkflowRuntime,
        store: WorkflowStore,
        chat: Arc<ChatService>,
        agents: AgentStore,
        rooms: RoomStore,
    ) -> Self {
        Self {
            runtime,
            store,
            chat,
            agents,
            rooms,
            active: Mutex::new(HashSet::new()),
            cancels: Mutex::new(HashMap::new()),
        }
    }

    pub async fn definitions(&self) -> Vec<WorkflowDefinition> {
        self.runtime.definitions().await
    }

    /// 启动一次运行；预检房间与脚本后返回已进入 `running` 的记录。
    pub async fn start(
        self: &Arc<Self>,
        name: &str,
        raw_room_id: &str,
        payload: Value,
    ) -> AppResult<WorkflowRun> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        if self.rooms.get_by_id(room_id).await?.is_none() {
            return Err(AppError::not_found(format!("房间不存在：{room_id}")));
        }
        let script = self.runtime.load(name, None).await?;
        let run = self
            .store
            .create_run(NewWorkflowRun {
                name: &script.name,
                version: script.version,
                script_hash: &script.script_hash,
                room_id,
                payload: &payload,
            })
            .await?;
        self.spawn_execution(run.clone(), script);
        Ok(run)
    }

    pub async fn list_runs(
        &self,
        raw_room_id: Option<&str>,
        raw_limit: Option<&str>,
    ) -> AppResult<Vec<WorkflowRun>> {
        let limit = match raw_limit.map(str::trim) {
            None | Some("") => DEFAULT_RUN_LIMIT,
            Some(value) => value
                .parse::<i64>()
                .ok()
                .filter(|limit| (1..=MAX_RUN_LIMIT).contains(limit))
                .ok_or_else(|| AppError::validation("limit 必须是 1–100 的整数"))?,
        };
        match raw_room_id {
            None => self.store.list_runs(limit).await,
            Some(raw) => {
                let room_id = parse_id_label(raw, "房间")?;
                if self.rooms.get_by_id(room_id).await?.is_none() {
                    return Err(AppError::not_found(format!("房间不存在：{room_id}")));
                }
                self.store.list_runs_by_room(room_id, limit).await
            }
        }
    }

    pub async fn get_run(&self, raw_id: &str) -> AppResult<WorkflowRunDetail> {
        let id = parse_id_label(raw_id, "工作流运行")?;
        let run = self
            .store
            .get_run(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("工作流运行不存在：{id}")))?;
        let steps = self.store.steps_of(id).await?;
        Ok(WorkflowRunDetail { run, steps })
    }

    /// 恢复暂停的运行：脚本必须与启动时完全一致。
    pub async fn resume(self: &Arc<Self>, raw_id: &str) -> AppResult<WorkflowRun> {
        let id = parse_id_label(raw_id, "工作流运行")?;
        let run = self
            .store
            .get_run(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("工作流运行不存在：{id}")))?;
        if run.status != WorkflowRunStatus::Paused {
            return Err(AppError::constraint("只有 paused 运行可以恢复"));
        }
        if self.active.lock().unwrap_or_else(|error| error.into_inner()).contains(&id) {
            return Err(AppError::constraint("运行已在执行"));
        }
        // 版本或文件变化都属于脚本变化，恢复必须显式拒绝而不是 404。
        let script = self
            .runtime
            .load(&run.name, Some(run.version))
            .await
            .map_err(|_| AppError::constraint("脚本已变化，无法恢复该运行"))?;
        if script.script_hash != run.script_hash {
            return Err(AppError::constraint("脚本已变化，无法恢复该运行"));
        }
        // 条件更新保证并发 resume 只有一个能进入执行。
        if !self.store.set_running(id).await? {
            return Err(AppError::constraint("运行状态已变化，无法恢复"));
        }
        let run = self
            .store
            .get_run(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("工作流运行不存在：{id}")))?;
        self.spawn_execution(run.clone(), script);
        Ok(run)
    }

    /// 取消运行；运行中的任务在下一个原语边界生效。
    pub async fn cancel(&self, raw_id: &str) -> AppResult<WorkflowRun> {
        let id = parse_id_label(raw_id, "工作流运行")?;
        let run = self
            .store
            .get_run(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("工作流运行不存在：{id}")))?;
        if run.status.is_terminal() {
            return Err(AppError::constraint("运行已结束，无法取消"));
        }
        if run.status == WorkflowRunStatus::Paused {
            if !self
                .store
                .finish(id, WorkflowRunStatus::Cancelled, None, None)
                .await?
            {
                return Err(AppError::constraint("运行状态已变化，无法取消"));
            }
        } else {
            // 先取出标志并释放锁，避免锁跨越 await。
            let flag = self
                .cancels
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .get(&id)
                .cloned();
            match flag {
                Some(flag) => flag.store(true, Ordering::SeqCst),
                // running 但没有活动执行（例如进程刚重启）：直接落为取消。
                None => {
                    if !self
                        .store
                        .finish(id, WorkflowRunStatus::Cancelled, None, None)
                        .await?
                    {
                        return Err(AppError::constraint("运行状态已变化，无法取消"));
                    }
                }
            }
        }
        self.store
            .get_run(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("工作流运行不存在：{id}")))
    }

    /// 进程启动时调用：遗留 running 运行暂停，步骤中断标记失败。
    pub async fn recover_after_restart(&self) -> AppResult<u64> {
        self.store.pause_running_after_restart().await
    }

    fn spawn_execution(self: &Arc<Self>, run: WorkflowRun, script: LoadedScript) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.active
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(run.id);
        self.cancels
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(run.id, cancel.clone());
        let service = Arc::clone(self);
        let run_id = run.id;
        tokio::spawn(async move {
            service.run_script(run, script, cancel).await;
            service
                .active
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .remove(&run_id);
            service
                .cancels
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .remove(&run_id);
        });
    }

    async fn run_script(
        &self,
        run: WorkflowRun,
        script: LoadedScript,
        cancel: Arc<AtomicBool>,
    ) {
        let agent = self.agent_callback(run.room_id);
        let outcome = self
            .runtime
            .execute(Execution {
                run_id: run.id,
                room_id: run.room_id,
                script,
                payload: run.payload.clone(),
                store: self.store.clone(),
                cancel,
                agent,
            })
            .await;
        let result = match outcome {
            Ok(outcome) => match outcome.status {
                ExecutionStatus::Completed => {
                    self.store
                        .finish(
                            run.id,
                            WorkflowRunStatus::Completed,
                            outcome.result.as_ref(),
                            None,
                        )
                        .await
                }
                ExecutionStatus::Stopped => {
                    self.store
                        .finish(
                            run.id,
                            WorkflowRunStatus::Stopped,
                            None,
                            outcome.error.as_deref(),
                        )
                        .await
                }
                ExecutionStatus::Cancelled => {
                    self.store
                        .finish(run.id, WorkflowRunStatus::Cancelled, None, None)
                        .await
                }
            },
            Err(error) => self.store.pause(run.id, &error.message).await,
        };
        if let Err(error) = result {
            tracing::error!(run_id = run.id, %error, "写入工作流运行终态失败");
        }
    }

    /// `agent` 原语：按 agentId 或房间主持人运行一次，返回运行结果。
    fn agent_callback(
        &self,
        room_id: i64,
    ) -> Arc<dyn Fn(&str, AgentCall) -> AppResult<Value> + Send + Sync> {
        let chat = Arc::clone(&self.chat);
        let agents = self.agents.clone();
        let rooms = self.rooms.clone();
        let handle = Handle::current();
        Arc::new(move |step_name, call| {
            let room = handle
                .block_on(rooms.get_by_id(room_id))?
                .ok_or_else(|| AppError::not_found(format!("房间不存在：{room_id}")))?;
            let agent_id = match call.agent_id {
                Some(id) => id,
                None => room
                    .moderator_agent_id
                    .ok_or_else(|| AppError::constraint("房间未设置主持人，无法运行 agent"))?,
            };
            let agent = handle
                .block_on(agents.get_by_id(agent_id))?
                .ok_or_else(|| AppError::not_found(format!("智能体不存在：{agent_id}")))?;
            if !room.member_ids.contains(&agent.id) {
                return Err(AppError::constraint(format!(
                    "智能体 {} 不是房间成员",
                    agent.id
                )));
            }
            if call.brief.trim().is_empty() {
                return Err(AppError::validation(format!(
                    "agent(\"{step_name}\") 缺少 brief"
                )));
            }
            let run = handle
                .block_on(chat.run_agent_queued(
                    room_id,
                    &agent,
                    &call.brief,
                    None,
                    RunAgentOptions {
                        stream: Some(false),
                        skip_room_context: true,
                        ..RunAgentOptions::default()
                    },
                ))?
                .ok_or_else(|| AppError::constraint("智能体运行在排队阶段被取消"))?;
            if run.status != RunStatus::Succeeded {
                return Err(AppError::validation(
                    run.error
                        .clone()
                        .unwrap_or_else(|| format!("智能体运行失败：{}", run.id)),
                ));
            }
            Ok(json!({
                "runId": run.id,
                "agentId": agent.id,
                "value": run.result.unwrap_or_default(),
            }))
        })
    }
}
