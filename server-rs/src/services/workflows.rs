//! 工作流运行生命周期：启动、执行、恢复、取消与重启清理。
//!
//! 运行在 tokio 任务中异步执行，脚本本身在 `spawn_blocking` 线程内同步运行；
//! `agent` 原语复用 `ChatService::run_agent_queued` 的房间串行队列。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde_json::{json, Value};
use tokio::runtime::Handle;

use crate::domain::run::RunStatus;
use crate::domain::workflow::{
    NewWorkflowRun, WorkflowDefinition, WorkflowRun, WorkflowRunDetail, WorkflowRunStatus,
    WorkflowStep, WorkflowStepKind, WorkflowStepStatus,
};
use crate::error::{AppError, AppResult};
use crate::services::callbacks::CallbackService;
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
    /// 终态回调服务；装配后注入，未注入时只落库不投递。
    callbacks: RwLock<Option<Arc<CallbackService>>>,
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
            callbacks: RwLock::new(None),
        }
    }

    pub fn set_callback_service(&self, callbacks: Arc<CallbackService>) {
        let mut current = self
            .callbacks
            .write()
            .unwrap_or_else(|error| error.into_inner());
        *current = Some(callbacks);
    }

    /// 终态回调入队；失败只告警，不影响运行终态。
    async fn notify_terminal(&self, run_id: i64) {
        let callbacks = self
            .callbacks
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        let Some(callbacks) = callbacks else {
            return;
        };
        match self.store.get_run(run_id).await {
            Ok(Some(run)) if run.status.is_terminal() => {
                if let Err(error) = callbacks.enqueue_workflow(&run).await {
                    tracing::warn!(run_id, %error, "工作流终态回调入队失败");
                }
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(run_id, %error, "读取工作流终态失败"),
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
        let script = self.runtime.load(name, None).await?;
        self.start_script(script, raw_room_id, payload, None).await
    }

    /// 按指定版本启动；触发器用它固定创建时的脚本版本。
    pub async fn start_version(
        self: &Arc<Self>,
        name: &str,
        version: i64,
        raw_room_id: &str,
        payload: Value,
    ) -> AppResult<WorkflowRun> {
        self.start_version_scoped(name, version, raw_room_id, payload, None)
            .await
    }

    /// 触发器启动：记录 trigger_id，终态可回调该触发器配置的地址。
    pub async fn start_version_from_trigger(
        self: &Arc<Self>,
        name: &str,
        version: i64,
        raw_room_id: &str,
        payload: Value,
        trigger_id: i64,
    ) -> AppResult<WorkflowRun> {
        self.start_version_scoped(name, version, raw_room_id, payload, Some(trigger_id))
            .await
    }

    async fn start_version_scoped(
        self: &Arc<Self>,
        name: &str,
        version: i64,
        raw_room_id: &str,
        payload: Value,
        trigger_id: Option<i64>,
    ) -> AppResult<WorkflowRun> {
        let script = self.runtime.load(name, Some(version)).await?;
        self.start_script(script, raw_room_id, payload, trigger_id)
            .await
    }

    /// 解析脚本供触发器创建时校验版本，不创建运行。
    pub async fn resolve_script(
        &self,
        name: &str,
        version: Option<i64>,
    ) -> AppResult<LoadedScript> {
        self.runtime.load(name, version).await
    }

    async fn start_script(
        self: &Arc<Self>,
        script: LoadedScript,
        raw_room_id: &str,
        payload: Value,
        trigger_id: Option<i64>,
    ) -> AppResult<WorkflowRun> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        if self.rooms.get_by_id(room_id).await?.is_none() {
            return Err(AppError::not_found(format!("房间不存在：{room_id}")));
        }
        let run = self
            .store
            .create_run(NewWorkflowRun {
                name: &script.name,
                version: script.version,
                script_hash: &script.script_hash,
                room_id,
                payload: &payload,
                trigger_id,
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
        self.resume_id(id).await
    }

    async fn resume_id(self: &Arc<Self>, id: i64) -> AppResult<WorkflowRun> {
        let run = self
            .store
            .get_run(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("工作流运行不存在：{id}")))?;
        if run.status != WorkflowRunStatus::Paused {
            return Err(AppError::constraint("只有 paused 运行可以恢复"));
        }
        if let Some(step) = self.store.waiting_step_of(id).await? {
            return Err(AppError::constraint(match step.kind {
                WorkflowStepKind::Ask => "运行正在等待回答，请先提交 answer",
                WorkflowStepKind::Wait => "运行正在等待信号，请先发送 signal",
                _ => "运行正在等待输入",
            }));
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

    /// 回答等待中的 ask 步骤，然后继续运行。
    pub async fn answer(self: &Arc<Self>, raw_id: &str, body: &Value) -> AppResult<WorkflowRun> {
        let id = parse_id_label(raw_id, "工作流运行")?;
        let step_name = body
            .get("step")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if step_name.is_empty() {
            return Err(AppError::validation("step 必填"));
        }
        let Some(answer) = body.get("answer") else {
            return Err(AppError::validation("answer 必填"));
        };
        self.complete_waiting(id, step_name, WorkflowStepKind::Ask, answer)
            .await?;
        self.resume_id(id).await
    }

    /// 向等待中的 wait 步骤发送信号 payload，然后继续运行。
    pub async fn signal(self: &Arc<Self>, raw_id: &str, body: &Value) -> AppResult<WorkflowRun> {
        let id = parse_id_label(raw_id, "工作流运行")?;
        let signal_name = body
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if signal_name.is_empty() {
            return Err(AppError::validation("name 必填"));
        }
        let payload = body.get("payload").cloned().unwrap_or(Value::Null);
        self.complete_waiting(id, signal_name, WorkflowStepKind::Wait, &payload)
            .await?;
        self.resume_id(id).await
    }

    async fn complete_waiting(
        &self,
        id: i64,
        step_name: &str,
        kind: WorkflowStepKind,
        value: &Value,
    ) -> AppResult<()> {
        let run = self
            .store
            .get_run(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("工作流运行不存在：{id}")))?;
        if run.status != WorkflowRunStatus::Paused {
            return Err(AppError::constraint("运行不在等待状态"));
        }
        let step = self
            .store
            .step_of(id, step_name)
            .await?
            .ok_or_else(|| AppError::not_found(format!("步骤不存在：{step_name}")))?;
        if step.kind != kind {
            return Err(AppError::validation("步骤类型不匹配"));
        }
        if step.status != WorkflowStepStatus::Waiting {
            return Err(AppError::constraint("步骤已处理，不能重复提交"));
        }
        let updated = match kind {
            WorkflowStepKind::Ask => self.store.answer_step(id, step_name, value).await?,
            WorkflowStepKind::Wait => self.store.signal_step(id, step_name, value).await?,
            _ => false,
        };
        if !updated {
            return Err(AppError::constraint("步骤已处理，不能重复提交"));
        }
        Ok(())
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
            self.store
                .fail_waiting_steps(id, "运行已取消")
                .await?;
            self.notify_terminal(id).await;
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
                    self.notify_terminal(id).await;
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
                    // 脚本 catch 了等待哨兵并正常返回时，等待步骤仍必须让运行保持暂停。
                    let waiting = self.store.waiting_step_of(run.id).await;
                    match waiting {
                        Ok(Some(step)) => {
                            self.store
                                .pause(run.id, &format!("等待：{}", waiting_message(&step)))
                                .await
                        }
                        Ok(None) => {
                            self.store
                                .finish(
                                    run.id,
                                    WorkflowRunStatus::Completed,
                                    outcome.result.as_ref(),
                                    None,
                                )
                                .await
                        }
                        Err(error) => Err(error),
                    }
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
                ExecutionStatus::Waiting(message) => {
                    let paused = self.store.pause(run.id, &format!("等待：{message}")).await;
                    if paused.is_ok() && self.cancel_requested(run.id) {
                        // 取消标志可能在等待落库前刚置位；避免运行停在 paused 而取消请求已返回。
                        match self.store.fail_waiting_steps(run.id, "运行已取消").await {
                            Ok(()) => {
                                self.store
                                    .finish(run.id, WorkflowRunStatus::Cancelled, None, None)
                                    .await
                            }
                            Err(error) => Err(error),
                        }
                    } else {
                        paused
                    }
                }
            },
            Err(error) => self.store.pause(run.id, &error.message).await,
        };
        if let Err(error) = result {
            tracing::error!(run_id = run.id, %error, "写入工作流运行终态失败");
        } else {
            self.notify_terminal(run.id).await;
        }
    }

    /// 该运行是否已被请求取消；取消标志存在且已置位才为真。
    fn cancel_requested(&self, run_id: i64) -> bool {
        self.cancels
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&run_id)
            .map(|flag| flag.load(Ordering::SeqCst))
            .unwrap_or(false)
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
                    None,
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

/// 等待步骤对应的暂停文案：`ask` 用问题，`wait` 用信号名。
fn waiting_message(step: &WorkflowStep) -> String {
    match step.kind {
        WorkflowStepKind::Ask => step
            .input
            .as_ref()
            .and_then(|input| input.get("question"))
            .and_then(Value::as_str)
            .unwrap_or("等待回答")
            .to_string(),
        WorkflowStepKind::Wait => format!("等待信号：{}", step.name),
        _ => "等待输入".to_string(),
    }
}
