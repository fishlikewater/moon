//! 房间级串行运行队列。
//!
//! 不变量：同一房间同一时刻最多一个 harness 运行；不同房间互不阻塞。
//! 调度顺序由每个房间的显式 ticket 队列（`RoomSlot::order`）决定，
//! 队首才去抢占房间锁；`pending` 计数覆盖排队与运行中，供会话归档/
//! 历史清理做 busy 拦截。
//!
//! 受管入口 `enqueue_managed` 额外登记可见任务快照，并允许在任务尚未
//! 开跑前取消；取消只阻止 job 执行，不改变串行与 FIFO 语义。

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tokio::sync::oneshot;

use crate::domain::now_ms;
use crate::error::{AppError, AppResult};
use crate::store::queue::{NewQueueJob, QueueStore};

/// 任务类型；用于前端文案与取消边界。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum QueueJobKind {
    Chat,
    Moderator,
    Discussion,
    Collaboration,
    Task,
}

impl QueueJobKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Moderator => "moderator",
            Self::Discussion => "discussion",
            Self::Collaboration => "collaboration",
            Self::Task => "task",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "chat" => Some(Self::Chat),
            "moderator" => Some(Self::Moderator),
            "discussion" => Some(Self::Discussion),
            "collaboration" => Some(Self::Collaboration),
            "task" => Some(Self::Task),
            _ => None,
        }
    }

    /// 只有用户消息触发的聊天/主持人任务可跨重启恢复；
    /// 讨论/委派/任务属于各自编排状态机，由启动恢复统一标记终态。
    pub const fn is_persistable(self) -> bool {
        matches!(self, Self::Chat | Self::Moderator)
    }
}

/// 任务状态：等待、运行中，以及运行结束后的终态。
///
/// 聊天/主持人任务保留终态供队列卡展示；其他编排任务结束后直接从快照移除。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum QueueJobState {
    Waiting,
    Running,
    Done,
    Failed,
    Skipped,
    Cancelled,
}

impl QueueJobState {
    /// 是否仍会启动（等待或运行中）。
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Waiting | Self::Running)
    }
}

/// 等待任务的移动方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueMoveDirection {
    Up,
    Down,
}

impl QueueMoveDirection {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            _ => None,
        }
    }
}

/// 计划内任务定位：前端按「第 index/total 位」展示。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueBatchRef {
    /// 触发的用户消息 id。
    pub batch_id: i64,
    /// 从 1 开始的计划内序号。
    pub index: usize,
    /// 计划总条数。
    pub total: usize,
}

/// 闭包结束时写入的终态；只有带结果槽的任务会保留终态。
#[derive(Debug, Clone)]
pub struct QueueJobOutcome {
    pub state: QueueJobState,
    pub error: Option<String>,
}

/// 入队时由调用方提供的展示信息。
#[derive(Debug, Clone)]
pub struct QueueJobInfo {
    pub agent_id: Option<i64>,
    pub label: String,
    pub kind: QueueJobKind,
    pub cancelable: bool,
    /// 触发本次运行的用户消息 id；只有 chat/moderator 任务携带。
    pub message_id: Option<i64>,
    /// 可编辑任务的最新指令槽；运行开始时读取，编辑排队消息时更新。
    pub instruction: Option<Arc<Mutex<String>>>,
    /// 调用方已通过 `reserve` 预登记的调度 ticket；用于保证消息处理顺序。
    pub ticket: Option<u64>,
    /// 发言计划批次定位；非计划任务为 None。
    pub batch: Option<QueueBatchRef>,
    /// 运行结果槽；`Some` 表示任务结束后保留终态，闭包返回前写入结果。
    pub outcome: Option<Arc<Mutex<Option<QueueJobOutcome>>>>,
}

/// 队列快照中的单个任务；字段直接序列化为前端类型。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueJob {
    pub id: u64,
    pub room_id: i64,
    pub agent_id: Option<i64>,
    pub label: String,
    pub kind: QueueJobKind,
    pub state: QueueJobState,
    /// 运行中与终态为 0；等待任务从 1 开始，按调度顺序递增。
    pub position: usize,
    pub enqueued_at: i64,
    pub started_at: Option<i64>,
    /// 终态落定时间；等待/运行中为 None。
    pub finished_at: Option<i64>,
    /// 失败摘要；成功与跳过为空，取消可带原因。
    pub error: Option<String>,
    /// 触发本次运行的用户消息 id；非聊天/主持人任务为 None。
    pub message_id: Option<i64>,
    /// 发言计划批次 id / 计划内序号 / 总条数；非计划任务为空。
    pub batch_id: Option<i64>,
    pub batch_index: Option<usize>,
    pub batch_total: Option<usize>,
}

/// 房间队列快照。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueSnapshot {
    pub room_id: i64,
    /// 暂停只阻止后续任务启动；运行中的任务不中断。
    pub paused: bool,
    /// 房间仍有排队或运行中的任务；空队列但忙碌表示正在收尾。
    pub busy: bool,
    pub jobs: Vec<QueueJob>,
}

/// 持久化入队参数；`row_id` 为 `Some` 表示启动恢复既有行。
#[derive(Debug, Clone)]
pub struct PersistJobSpec {
    pub row_id: Option<i64>,
    pub instruction: String,
    pub moderator_trigger_message_id: Option<i64>,
    pub message_id: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueCancelError {
    NotFound,
    Running,
    NotCancelable,
}

struct JobEntry {
    id: u64,
    room_id: i64,
    agent_id: Option<i64>,
    label: String,
    kind: QueueJobKind,
    cancelable: bool,
    state: QueueJobState,
    enqueued_at: i64,
    started_at: Option<i64>,
    finished_at: Option<i64>,
    error: Option<String>,
    message_id: Option<i64>,
    /// 发言计划批次定位；非计划任务为 None。
    batch: Option<QueueBatchRef>,
    /// 可编辑任务的最新指令；运行闭包通过该槽读取编辑结果。
    instruction: Option<Arc<Mutex<String>>>,
    cancel: Arc<AtomicBool>,
    /// 运行结果槽；None 表示结束后从快照移除，Some 表示保留终态。
    outcome: Option<Arc<Mutex<Option<QueueJobOutcome>>>>,
    /// 对应 `room_queue_jobs.id`；未持久化任务为 None。
    persist_row: Option<i64>,
}

struct RoomSlot {
    lock: Arc<tokio::sync::Mutex<()>>,
    pending: AtomicUsize,
    jobs: Mutex<HashMap<u64, JobEntry>>,
    /// 显式调度顺序：只有队首任务才会尝试抢占 `lock`。
    order: Mutex<VecDeque<u64>>,
    next_id: AtomicU64,
    paused: AtomicBool,
    /// 「继续下一位」的放行预算：paused 下每消费 1 个预算只启动一条任务。
    step_budget: AtomicUsize,
    /// 顺序、锁与暂停状态变化时唤醒所有等待者；等待者重新竞争。
    resume: tokio::sync::Notify,
}

/// 受管任务的启动判定：顺序位与运行中状态在同一临界区切换，避免
/// 「快照显示 A 是下一条、实际先跑 B」。
enum StartDecision {
    Running,
    Cancelled,
    NotHead,
    /// 仍是队首但暂停且没有逐条预算：保持房间锁等待继续下一位或恢复。
    Wait,
}

/// 房间锁租约：先释放锁再唤醒等待者，避免被唤醒者抢在析构前重试失败。
struct Lease {
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
    slot: Arc<RoomSlot>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        drop(self.guard.take());
        self.slot.resume.notify_waiters();
    }
}

impl RoomSlot {
    /// 把任务登记进显式顺序队列；调用方随后等待自己成为队首。
    fn register(&self, id: u64) {
        self.order
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push_back(id);
        self.resume.notify_waiters();
    }

    /// 把任务移出顺序队列；已自行离开（或从未登记）时无操作。
    fn remove_ticket(&self, id: u64) {
        let mut order = self.order.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(position) = order.iter().position(|ticket| *ticket == id) {
            order.remove(position);
        }
        drop(order);
        self.resume.notify_waiters();
    }

    fn is_head(&self, id: u64) -> bool {
        self.order
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .front()
            == Some(&id)
    }

    /// 等待成为队首并拿到房间锁；无取消语义的入口使用。
    async fn acquire(self: &Arc<Self>, id: u64) -> Lease {
        loop {
            // 先注册通知再检查条件，避免检查与 await 之间丢掉唤醒。
            let notified = self.resume.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_head(id) {
                if let Ok(guard) = self.lock.clone().try_lock_owned() {
                    return Lease {
                        guard: Some(guard),
                        slot: self.clone(),
                    };
                }
            }
            notified.await;
        }
    }

    /// 等待成为队首并拿到房间锁；等待期间被取消时返回 None。
    async fn acquire_or_cancelled(
        self: &Arc<Self>,
        id: u64,
        cancel: &AtomicBool,
    ) -> Option<Lease> {
        loop {
            let notified = self.resume.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if cancel.load(Ordering::SeqCst) {
                self.remove_ticket(id);
                return None;
            }
            if self.is_head(id) {
                if let Ok(guard) = self.lock.clone().try_lock_owned() {
                    return Some(Lease {
                        guard: Some(guard),
                        slot: self.clone(),
                    });
                }
            }
            notified.await;
        }
    }

    /// 等一次唤醒；返回后由调用方重新检查暂停/取消条件。
    async fn wait_resume(&self, cancel: Option<&AtomicBool>) {
        let notified = self.resume.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if !self.paused.load(Ordering::SeqCst)
            || cancel.is_some_and(|cancel| cancel.load(Ordering::SeqCst))
        {
            return;
        }
        notified.await;
    }

    /// 消费一个「继续下一位」预算；paused 下只允许一次启动。
    fn take_step(&self) -> bool {
        let mut current = self.step_budget.load(Ordering::SeqCst);
        loop {
            if current == 0 {
                return false;
            }
            match self.step_budget.compare_exchange(
                current,
                current - 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
    }
}

#[derive(Default)]
pub struct RoomRunQueue {
    slots: Mutex<HashMap<i64, Arc<RoomSlot>>>,
    store: Option<QueueStore>,
}

impl RoomRunQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// 带持久化的运行时装配；单测可用 `new()` 保持纯内存。
    pub fn with_store(store: QueueStore) -> Self {
        Self {
            store: Some(store),
            ..Self::default()
        }
    }

    /// 持久化后端；`None` 表示当前队列不落库（单测或未配置）。
    pub fn store(&self) -> Option<&QueueStore> {
        self.store.as_ref()
    }

    fn slot(&self, room_id: i64) -> Arc<RoomSlot> {
        let mut slots = self.slots.lock().unwrap_or_else(|error| error.into_inner());
        slots
            .entry(room_id)
            .or_insert_with(|| {
                Arc::new(RoomSlot {
                    lock: Arc::new(tokio::sync::Mutex::new(())),
                    pending: AtomicUsize::new(0),
                    jobs: Mutex::new(HashMap::new()),
                    order: Mutex::new(VecDeque::new()),
                    next_id: AtomicU64::new(1),
                    paused: AtomicBool::new(false),
                    step_budget: AtomicUsize::new(0),
                    resume: tokio::sync::Notify::new(),
                })
            })
            .clone()
    }

    /// 启动时把库中暂停状态写入内存；没有任务的暂停房间也预建 slot。
    pub fn seed_paused(&self, room_ids: &[i64]) {
        for room_id in room_ids {
            self.slot(*room_id).paused.store(true, Ordering::SeqCst);
        }
    }

    /// 更新暂停状态并落库；恢复时唤醒正在等待闸门的任务。
    pub async fn set_paused(&self, room_id: i64, paused: bool) -> AppResult<QueueSnapshot> {
        if let Some(store) = &self.store {
            store.set_paused(room_id, paused).await?;
        }
        let slot = self.slot(room_id);
        slot.paused.store(paused, Ordering::SeqCst);
        if !paused {
            // 全量恢复：清空逐条放行预算，唤醒所有等待者重新竞争。
            slot.step_budget.store(0, Ordering::SeqCst);
            slot.resume.notify_waiters();
        }
        Ok(self.snapshot(room_id))
    }

    /// 继续下一位：paused 下放行一条任务后保持暂停；非暂停时幂等返回快照。
    pub async fn step(&self, room_id: i64) -> AppResult<QueueSnapshot> {
        let slot = self.slot(room_id);
        if slot.paused.load(Ordering::SeqCst) {
            slot.step_budget.fetch_add(1, Ordering::SeqCst);
            slot.resume.notify_waiters();
        }
        Ok(self.snapshot(room_id))
    }

    /// 停止全部：取消所有等待任务、清空逐条预算并取消暂停；运行中与终态保留。
    pub async fn stop_all(&self, room_id: i64) -> AppResult<QueueSnapshot> {
        let slot = self.slot(room_id);
        let mut persist_rows = Vec::new();
        let mut remove_ids = Vec::new();
        {
            let mut jobs = slot.jobs.lock().unwrap_or_else(|error| error.into_inner());
            for entry in jobs.values_mut() {
                if entry.state != QueueJobState::Waiting {
                    continue;
                }
                entry.cancel.store(true, Ordering::SeqCst);
                if let Some(row) = entry.persist_row.take() {
                    persist_rows.push(row);
                }
                if entry.outcome.is_some() {
                    entry.state = QueueJobState::Cancelled;
                    entry.finished_at = Some(now_ms());
                    entry.error = None;
                } else {
                    remove_ids.push(entry.id);
                }
            }
            // 无结果槽的编排任务保持旧语义：结束后直接离开快照。
            for id in remove_ids {
                jobs.remove(&id);
            }
        }
        {
            let mut order = slot.order.lock().unwrap_or_else(|error| error.into_inner());
            order.clear();
        }
        slot.step_budget.store(0, Ordering::SeqCst);
        slot.paused.store(false, Ordering::SeqCst);
        if let Some(store) = &self.store {
            if let Err(error) = store.set_paused(room_id, false).await {
                tracing::warn!(
                    event = "queue_stop_all_persist_failed",
                    room_id,
                    error = %error.message,
                    "queue stop-all pause persist failed"
                );
            }
        }
        for row in persist_rows {
            self.delete_persisted(Some(row)).await;
        }
        slot.resume.notify_waiters();
        Ok(self.snapshot(room_id))
    }

    /// 把任务排入指定房间的 FIFO 队列，返回该任务自身的结果。
    ///
    /// 等待与执行期间 `is_busy` 均为 true；任务 panic 时由 guard 归还计数。
    pub async fn enqueue<F, Fut, T>(&self, room_id: i64, job: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let slot = self.slot(room_id);
        slot.pending.fetch_add(1, Ordering::SeqCst);
        let _pending = PendingGuard(slot.clone());
        let id = slot.next_id.fetch_add(1, Ordering::SeqCst);
        slot.register(id);
        let _ticket = TicketGuard {
            slot: slot.clone(),
            id,
        };
        let _lease = slot.acquire(id).await;
        slot.remove_ticket(id);
        job().await
    }

    /// 出队后先异步检查前置条件；不满足时跳过任务并返回 None。
    ///
    /// 用于讨论停止等场景：排队期间状态可能已变化，不能再启动运行。
    pub async fn enqueue_when<G, FutG, F, Fut, T>(
        &self,
        room_id: i64,
        should_run: G,
        job: F,
    ) -> Option<T>
    where
        G: Fn() -> FutG,
        FutG: Future<Output = bool>,
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let slot = self.slot(room_id);
        slot.pending.fetch_add(1, Ordering::SeqCst);
        let _pending = PendingGuard(slot.clone());
        let id = slot.next_id.fetch_add(1, Ordering::SeqCst);
        slot.register(id);
        let _ticket = TicketGuard {
            slot: slot.clone(),
            id,
        };
        let _lease = slot.acquire(id).await;
        slot.remove_ticket(id);
        if !should_run().await {
            return None;
        }
        Some(job().await)
    }

    /// 登记并执行一个可见任务；开跑前已被取消时跳过 job 并返回 None。
    ///
    /// 取消判定在获得房间锁之后、调用 job 之前，并在 `jobs` 锁内完成，
    /// 因此「取消」与「刚开始运行」不会同时成立。
    pub async fn enqueue_managed<F, Fut, T>(
        &self,
        room_id: i64,
        info: QueueJobInfo,
        job: F,
    ) -> Option<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        self.enqueue_managed_when(room_id, info, || async { true }, job)
            .await
    }

    /// 受管入口的带前置条件版本：出队后先异步检查 `should_run`，
    /// 不满足时跳过并返回 None（讨论停止等场景）。
    pub async fn enqueue_managed_when<G, FutG, F, Fut, T>(
        &self,
        room_id: i64,
        info: QueueJobInfo,
        should_run: G,
        job: F,
    ) -> Option<T>
    where
        G: Fn() -> FutG,
        FutG: Future<Output = bool>,
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        self.enqueue_managed_inner(room_id, info, None, None, should_run, job)
            .await
    }

    /// 持久化受管入口：尚未开跑的任务写入 `room_queue_jobs`，
    /// 开跑或取消时删除行。`spec.row_id = Some` 表示启动恢复既有行。
    pub async fn enqueue_managed_persisted<F, Fut, T>(
        &self,
        room_id: i64,
        info: QueueJobInfo,
        spec: PersistJobSpec,
        job: F,
    ) -> AppResult<Option<T>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let row_id = match self.persist_row(room_id, &info, spec).await {
            Ok(row_id) => row_id,
            Err(error) => {
                // 预留 ticket 后落库失败：释放顺序位，避免后续任务被卡住。
                if let Some(ticket) = info.ticket {
                    self.slot(room_id).remove_ticket(ticket);
                }
                return Err(error);
            }
        };
        let result = self
            .enqueue_managed_inner(room_id, info, Some(row_id), None, || async { true }, job)
            .await;
        Ok(result)
    }

    /// 启动恢复入口：登记房间锁等待后通过 `waiting` 通知调用方，
    /// 用于恢复驱动按行顺序确定性派发下一条任务。
    pub(crate) async fn enqueue_managed_restored<F, Fut, T>(
        &self,
        room_id: i64,
        info: QueueJobInfo,
        spec: PersistJobSpec,
        waiting: oneshot::Sender<()>,
        job: F,
    ) -> AppResult<Option<T>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let row_id = self.persist_row(room_id, &info, spec).await?;
        let result = self
            .enqueue_managed_inner(
                room_id,
                info,
                Some(row_id),
                Some(waiting),
                || async { true },
                job,
            )
            .await;
        Ok(result)
    }

    /// 取得或登记持久化行：恢复任务直接复用既有行，新入队任务先插入。
    async fn persist_row(
        &self,
        room_id: i64,
        info: &QueueJobInfo,
        spec: PersistJobSpec,
    ) -> AppResult<i64> {
        let store = self
            .store
            .as_ref()
            .ok_or_else(|| AppError::internal("队列持久化未配置"))?;
        match spec.row_id {
            Some(row_id) => Ok(row_id),
            None => {
                let agent_id = info
                    .agent_id
                    .ok_or_else(|| AppError::internal("持久化队列任务缺少智能体"))?;
                Ok(store
                    .insert(NewQueueJob {
                        room_id,
                        agent_id,
                        label: info.label.clone(),
                        kind: info.kind.as_str().to_string(),
                        instruction: spec.instruction,
                        moderator_trigger_message_id: spec.moderator_trigger_message_id,
                        message_id: spec.message_id,
                        enqueued_at: now_ms(),
                    })
                    .await?)
            }
        }
    }

    /// 受管任务核心：登记快照 → 等待房间锁与暂停闸门 → 取消/前置检查 →
    /// 删除持久化行 → 执行。持久化行在真正开跑前删除，保证重启只恢复
    /// 从未开跑的任务。
    async fn enqueue_managed_inner<G, FutG, F, Fut, T>(
        &self,
        room_id: i64,
        info: QueueJobInfo,
        persist_row: Option<i64>,
        waiting: Option<oneshot::Sender<()>>,
        should_run: G,
        job: F,
    ) -> Option<T>
    where
        G: Fn() -> FutG,
        FutG: Future<Output = bool>,
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let slot = self.slot(room_id);
        let id = match info.ticket {
            Some(id) => id,
            None => {
                let id = slot.next_id.fetch_add(1, Ordering::SeqCst);
                slot.register(id);
                id
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut jobs = slot.jobs.lock().unwrap_or_else(|error| error.into_inner());
            // 新一轮聊天/主持人任务入队时清掉上一轮的终态卡；同批次后续任务保留已完成卡。
            // 无结果槽的编排任务不保留终态，也不清理既有终态。
            let keep_batch = info.batch.map(|batch| batch.batch_id);
            if info.outcome.is_some() {
                jobs.retain(|_, entry| {
                    entry.state.is_active()
                        || (keep_batch.is_some()
                            && entry.batch.map(|batch| batch.batch_id) == keep_batch)
                });
            }
            jobs.insert(
                id,
                JobEntry {
                    id,
                    room_id,
                    agent_id: info.agent_id,
                    label: info.label,
                    kind: info.kind,
                    cancelable: info.cancelable,
                    state: QueueJobState::Waiting,
                    enqueued_at: now_ms(),
                    started_at: None,
                    finished_at: None,
                    error: None,
                    message_id: info.message_id,
                    batch: info.batch,
                    instruction: info.instruction,
                    cancel: cancel.clone(),
                    outcome: info.outcome,
                    persist_row,
                },
            );
        }
        // guard 覆盖 panic/提前返回：带结果槽的任务落终态，其余移除。
        let _job = JobGuard {
            slot: slot.clone(),
            id,
        };
        slot.pending.fetch_add(1, Ordering::SeqCst);
        let _pending = PendingGuard(slot.clone());

        // 顺序位已在入口预登记（reserve）或由上面的 None 分支登记；
        // 这里只建立移除兜底。恢复驱动在本行登记后收到通知，因此下一行
        // 一定排在本行之后，恢复顺序不受 tokio 调度影响。
        let _ticket = TicketGuard {
            slot: slot.clone(),
            id,
        };
        if let Some(sender) = waiting {
            let _ = sender.send(());
        }
        // 拿到锁不等于轮到自己：暂停期间 promote 可以把别的任务插到前面，
        // 因此出队与切换运行中必须在同一临界区完成。
        let _lease = 'lease: loop {
            let Some(lease) = slot.acquire_or_cancelled(id, &cancel).await else {
                // 取消早于获得房间锁：cancel 已落终态（或移除）并删除持久化行。
                return None;
            };
            // 暂停期间由队首持有房间锁等待；「继续下一位」预算在确认仍是队首后、
            // 与切换到运行中的同一临界区内消费，promote/move 抢到队首时不会落空。
            loop {
                if cancel.load(Ordering::SeqCst) {
                    drop(lease);
                    return None;
                }
                let decision = {
                    let mut jobs = slot.jobs.lock().unwrap_or_else(|error| error.into_inner());
                    match jobs.get_mut(&id) {
                        Some(entry) if !entry.cancel.load(Ordering::SeqCst) => {
                            let mut order =
                                slot.order.lock().unwrap_or_else(|error| error.into_inner());
                            if order.front() != Some(&id) {
                                StartDecision::NotHead
                            } else if slot.paused.load(Ordering::SeqCst) && !slot.take_step() {
                                StartDecision::Wait
                            } else {
                                order.pop_front();
                                drop(order);
                                entry.state = QueueJobState::Running;
                                entry.started_at = Some(now_ms());
                                StartDecision::Running
                            }
                        }
                        // 已被取消：entry 已落终态或移除。
                        _ => StartDecision::Cancelled,
                    }
                };
                match decision {
                    StartDecision::Running => break 'lease lease,
                    StartDecision::Wait => slot.wait_resume(Some(&cancel)).await,
                    StartDecision::NotHead => {
                        // 暂停闸门期间被插队：让出房间锁，按新顺序重新竞争。
                        drop(lease);
                        break;
                    }
                    StartDecision::Cancelled => {
                        drop(lease);
                        return None;
                    }
                }
            }
        };
        if !should_run().await {
            self.delete_persisted(persist_row).await;
            finish_or_remove_job(&slot, id, QueueJobState::Skipped);
            return None;
        }
        self.delete_persisted(persist_row).await;
        let result = job().await;
        // 先落终态再释放房间锁，避免下一任务已 running 时本任务仍显示运行中。
        finish_or_remove_job(&slot, id, QueueJobState::Done);
        Some(result)
    }

    /// 当前房间的队列快照：运行中优先，等待按调度顺序，终态排在最后。
    pub fn snapshot(&self, room_id: i64) -> QueueSnapshot {
        let slot = {
            let slots = self.slots.lock().unwrap_or_else(|error| error.into_inner());
            slots.get(&room_id).cloned()
        };
        let Some(slot) = slot else {
            return QueueSnapshot {
                room_id,
                paused: false,
                busy: false,
                jobs: Vec::new(),
            };
        };
        let busy = slot.pending.load(Ordering::SeqCst) > 0;
        let mut entries: Vec<QueueJob> = {
            let jobs = slot.jobs.lock().unwrap_or_else(|error| error.into_inner());
            jobs.values()
                .map(|entry| QueueJob {
                    id: entry.id,
                    room_id: entry.room_id,
                    agent_id: entry.agent_id,
                    label: entry.label.clone(),
                    kind: entry.kind,
                    state: entry.state,
                    position: 0,
                    enqueued_at: entry.enqueued_at,
                    started_at: entry.started_at,
                    finished_at: entry.finished_at,
                    error: entry.error.clone(),
                    message_id: entry.message_id,
                    batch_id: entry.batch.map(|batch| batch.batch_id),
                    batch_index: entry.batch.map(|batch| batch.index),
                    batch_total: entry.batch.map(|batch| batch.total),
                })
                .collect()
        };
        // 排队顺序来自显式 ticket 队列；不在 order 中的排队任务只可能
        // 处于「已拿到锁、即将切换运行中」的瞬间，按 id 排在最后。
        let order_index: HashMap<u64, usize> = slot
            .order
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, index))
            .collect();
        entries.sort_by_key(|job| match job.state {
            QueueJobState::Running => (0, 0, job.id),
            QueueJobState::Waiting => (
                1,
                order_index.get(&job.id).copied().unwrap_or(usize::MAX),
                job.id,
            ),
            _ => (2, job.finished_at.unwrap_or(0) as usize, job.id),
        });
        let mut position = 0;
        for job in &mut entries {
            if job.state == QueueJobState::Waiting {
                position += 1;
                job.position = position;
            }
        }
        QueueSnapshot {
            room_id,
            paused: slot.paused.load(Ordering::SeqCst),
            busy,
            jobs: entries,
        }
    }

    /// 预登记一个调度 ticket；调用方随后把它交给受管入口，保证多个任务
    /// 按调用方观察到的顺序启动（消息处理先到先排）。
    pub fn reserve(&self, room_id: i64) -> u64 {
        let slot = self.slot(room_id);
        let id = slot.next_id.fetch_add(1, Ordering::SeqCst);
        slot.register(id);
        id
    }

    /// 单个排队/运行中任务的内存视图；不存在时返回 None。
    ///
    /// 复用快照以保证 `position` 与队列面板一致（排队从 1 开始）。
    pub fn job(&self, room_id: i64, job_id: u64) -> Option<QueueJob> {
        self.snapshot(room_id)
            .jobs
            .into_iter()
            .find(|job| job.id == job_id)
    }

    /// 原子更新排队任务的最新指令，返回其持久化行 id。
    ///
    /// 与取消同一边界：运行中返回 `Running`，任务已离开排队返回
    /// `NotFound`；指令槽缺失（非可编辑入口）返回 `NotCancelable`。
    pub fn update_instruction(
        &self,
        room_id: i64,
        job_id: u64,
        instruction: &str,
    ) -> Result<Option<i64>, QueueCancelError> {
        let slot = {
            let slots = self.slots.lock().unwrap_or_else(|error| error.into_inner());
            slots.get(&room_id).cloned()
        };
        let Some(slot) = slot else {
            return Err(QueueCancelError::NotFound);
        };
        let jobs = slot.jobs.lock().unwrap_or_else(|error| error.into_inner());
        let Some(entry) = jobs.get(&job_id) else {
            return Err(QueueCancelError::NotFound);
        };
        match entry.state {
            QueueJobState::Running => return Err(QueueCancelError::Running),
            QueueJobState::Waiting => {}
            // 终态任务已离开等待序列。
            _ => return Err(QueueCancelError::NotFound),
        }
        if !entry.cancelable {
            return Err(QueueCancelError::NotCancelable);
        }
        let Some(instruction_slot) = entry.instruction.as_ref() else {
            return Err(QueueCancelError::NotCancelable);
        };
        *instruction_slot
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = instruction.to_string();
        Ok(entry.persist_row)
    }

    /// 取消仍在排队的任务；运行中或不可取消时返回错误，未知任务也是错误。
    pub async fn cancel(&self, room_id: i64, job_id: u64) -> Result<(), QueueCancelError> {
        let slot = {
            let slots = self.slots.lock().unwrap_or_else(|error| error.into_inner());
            slots.get(&room_id).cloned()
        };
        let Some(slot) = slot else {
            return Err(QueueCancelError::NotFound);
        };
        let persist_row = {
            let mut jobs = slot.jobs.lock().unwrap_or_else(|error| error.into_inner());
            let Some(entry) = jobs.get_mut(&job_id) else {
                return Err(QueueCancelError::NotFound);
            };
            match entry.state {
                QueueJobState::Running => return Err(QueueCancelError::Running),
                QueueJobState::Waiting if !entry.cancelable => {
                    return Err(QueueCancelError::NotCancelable)
                }
                QueueJobState::Waiting => {}
                // 终态任务不能再次取消。
                _ => return Err(QueueCancelError::NotFound),
            }
            entry.cancel.store(true, Ordering::SeqCst);
            let persist_row = entry.persist_row.take();
            if entry.outcome.is_some() {
                // 保留终态卡：等待中的计划任务被取消后仍可看到「已取消」。
                entry.state = QueueJobState::Cancelled;
                entry.finished_at = Some(now_ms());
                entry.error = None;
            } else {
                jobs.remove(&job_id);
            }
            persist_row
        };
        // 等待闸门的任务可能正持有房间锁：唤醒后它会看到取消标志并释放锁。
        slot.remove_ticket(job_id);
        slot.resume.notify_waiters();
        self.delete_persisted(persist_row).await;
        Ok(())
    }

    /// 把排队中的任务移到队首；已是队首时幂等返回。
    ///
    /// 只调整下一条启动顺序，不中断运行中的任务。
    pub async fn promote(&self, room_id: i64, job_id: u64) -> Result<(), QueueCancelError> {
        let slot = {
            let slots = self.slots.lock().unwrap_or_else(|error| error.into_inner());
            slots.get(&room_id).cloned()
        };
        let Some(slot) = slot else {
            return Err(QueueCancelError::NotFound);
        };
        {
            let jobs = slot.jobs.lock().unwrap_or_else(|error| error.into_inner());
            let Some(entry) = jobs.get(&job_id) else {
                return Err(QueueCancelError::NotFound);
            };
            match entry.state {
                QueueJobState::Running => return Err(QueueCancelError::Running),
                QueueJobState::Waiting if !entry.cancelable => {
                    return Err(QueueCancelError::NotCancelable)
                }
                QueueJobState::Waiting => {}
                _ => return Err(QueueCancelError::NotFound),
            }
        }
        let mut order = slot.order.lock().unwrap_or_else(|error| error.into_inner());
        let Some(position) = order.iter().position(|ticket| *ticket == job_id) else {
            // 已拿到房间锁、即将切换运行中的任务不再接受排序调整。
            return Err(QueueCancelError::Running);
        };
        if position > 0 {
            order.remove(position);
            order.push_front(job_id);
        }
        drop(order);
        slot.resume.notify_waiters();
        Ok(())
    }

    /// 等待任务上移/下移一位；端点幂等，运行中或终态返回错误。
    pub async fn move_job(
        &self,
        room_id: i64,
        job_id: u64,
        direction: QueueMoveDirection,
    ) -> Result<(), QueueCancelError> {
        let slot = {
            let slots = self.slots.lock().unwrap_or_else(|error| error.into_inner());
            slots.get(&room_id).cloned()
        };
        let Some(slot) = slot else {
            return Err(QueueCancelError::NotFound);
        };
        {
            let jobs = slot.jobs.lock().unwrap_or_else(|error| error.into_inner());
            let Some(entry) = jobs.get(&job_id) else {
                return Err(QueueCancelError::NotFound);
            };
            match entry.state {
                QueueJobState::Running => return Err(QueueCancelError::Running),
                QueueJobState::Waiting if !entry.cancelable => {
                    return Err(QueueCancelError::NotCancelable)
                }
                QueueJobState::Waiting => {}
                _ => return Err(QueueCancelError::NotFound),
            }
        }
        let mut order = slot.order.lock().unwrap_or_else(|error| error.into_inner());
        let Some(position) = order.iter().position(|ticket| *ticket == job_id) else {
            // 已拿到房间锁、即将切换运行中的任务不再接受排序调整。
            return Err(QueueCancelError::Running);
        };
        let target = match direction {
            QueueMoveDirection::Up => position.checked_sub(1),
            QueueMoveDirection::Down => (position + 1 < order.len()).then_some(position + 1),
        };
        if let Some(target) = target {
            order.swap(position, target);
        }
        drop(order);
        slot.resume.notify_waiters();
        Ok(())
    }

    /// 删除待执行行；删除失败只记录日志，不阻断已开始的运行。
    async fn delete_persisted(&self, persist_row: Option<i64>) {
        let (Some(store), Some(row_id)) = (self.store.as_ref(), persist_row) else {
            return;
        };
        if let Err(error) = store.delete(row_id).await {
            tracing::warn!(
                event = "queue_persist_delete_failed",
                row_id,
                error = %error.message,
                "queue persistence row delete failed"
            );
        }
    }

    /// 房间当前是否有排队或运行中的任务。
    pub fn is_busy(&self, room_id: i64) -> bool {
        self.slots
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&room_id)
            .is_some_and(|slot| slot.pending.load(Ordering::SeqCst) > 0)
    }
}

struct PendingGuard(Arc<RoomSlot>);

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.0.pending.fetch_sub(1, Ordering::SeqCst);
    }
}

struct TicketGuard {
    slot: Arc<RoomSlot>,
    id: u64,
}

impl Drop for TicketGuard {
    fn drop(&mut self) {
        self.slot.remove_ticket(self.id);
    }
}

struct JobGuard {
    slot: Arc<RoomSlot>,
    id: u64,
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        // panic/提前返回兜底：带结果槽的任务记失败终态，其余移除。
        finish_or_remove_job(&self.slot, self.id, QueueJobState::Failed);
    }
}

/// 任务结束时落终态或从快照移除。
///
/// 带结果槽的任务保留 `done/failed/skipped/cancelled` 终态；其他编排任务
/// 直接移除。`fallback` 用于闭包返回但未写入结果的异常路径。
fn finish_or_remove_job(slot: &RoomSlot, id: u64, fallback: QueueJobState) {
    let mut jobs = slot.jobs.lock().unwrap_or_else(|error| error.into_inner());
    let Some(entry) = jobs.get(&id) else {
        return;
    };
    if !entry.state.is_active() {
        // 已由取消/停止全部落过终态，保留快照。
        return;
    }
    if entry.outcome.is_none() {
        jobs.remove(&id);
        return;
    }
    let outcome = entry
        .outcome
        .as_ref()
        .and_then(|slot| slot.lock().unwrap_or_else(|error| error.into_inner()).take());
    let entry = jobs.get_mut(&id).expect("entry 已确认存在");
    let (state, error) = match outcome {
        Some(outcome) => (outcome.state, outcome.error),
        None => (fallback, None),
    };
    entry.state = state;
    entry.error = error;
    entry.finished_at = Some(now_ms());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn info(label: &str, cancelable: bool) -> QueueJobInfo {
        QueueJobInfo {
            agent_id: None,
            label: label.to_string(),
            kind: QueueJobKind::Chat,
            cancelable,
            message_id: None,
            instruction: None,
            ticket: None,
            batch: None,
            outcome: None,
        }
    }

    fn job_snapshot(queue: &RoomRunQueue, room_id: i64) -> Vec<QueueJob> {
        queue.snapshot(room_id).jobs
    }

    #[tokio::test]
    async fn serializes_same_room_and_parallelizes_rooms() {
        let queue = Arc::new(RoomRunQueue::new());
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));

        let mut handles = Vec::new();
        for room in [1_i64, 1, 2] {
            let queue = queue.clone();
            let active = active.clone();
            let max_active = max_active.clone();
            handles.push(tokio::spawn(async move {
                queue
                    .enqueue(room, || async move {
                        let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                        max_active.fetch_max(current, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        active.fetch_sub(1, Ordering::SeqCst);
                    })
                    .await;
            }));
        }
        for handle in handles {
            handle.await.unwrap();
        }

        assert_eq!(max_active.load(Ordering::SeqCst), 2, "不同房间可并行，同房间串行");
        assert!(!queue.is_busy(1));
        assert!(!queue.is_busy(2));
    }

    #[tokio::test]
    async fn reports_busy_while_queued() {
        let queue = Arc::new(RoomRunQueue::new());
        let (release, wait) = tokio::sync::oneshot::channel::<()>();

        let first = {
            let queue = queue.clone();
            tokio::spawn(async move {
                queue
                    .enqueue(7, || async {
                        let _ = wait.await;
                    })
                    .await;
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(queue.is_busy(7));

        let second = {
            let queue = queue.clone();
            tokio::spawn(async move {
                queue.enqueue(7, || async {}).await;
            })
        };
        release.send(()).unwrap();
        first.await.unwrap();
        second.await.unwrap();
        assert!(!queue.is_busy(7));
    }

    #[tokio::test]
    async fn managed_jobs_report_positions_and_cleanup() {
        let queue = Arc::new(RoomRunQueue::new());
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let wait = Arc::new(tokio::sync::Mutex::new(Some(wait)));

        let first = {
            let queue = queue.clone();
            let wait = wait.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(3, info("甲", true), || async move {
                        let wait = wait.lock().await.take().unwrap();
                        let _ = wait.await;
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        let second = {
            let queue = queue.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(3, info("乙", true), || async {})
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        let third = {
            let queue = queue.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(3, info("丙", true), || async {})
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;

        let jobs = job_snapshot(&queue, 3);
        assert_eq!(jobs.len(), 3, "{jobs:?}");
        assert_eq!(jobs[0].label, "甲");
        assert_eq!(jobs[0].state, QueueJobState::Running);
        assert_eq!(jobs[0].position, 0);
        assert_eq!((jobs[1].label.as_str(), jobs[1].position), ("乙", 1));
        assert_eq!((jobs[2].label.as_str(), jobs[2].position), ("丙", 2));
        assert_eq!(jobs[1].state, QueueJobState::Waiting);

        release.send(()).unwrap();
        first.await.unwrap().unwrap();
        second.await.unwrap().unwrap();
        third.await.unwrap().unwrap();
        assert!(job_snapshot(&queue, 3).is_empty());
        assert!(!queue.is_busy(3));
    }

    #[tokio::test]
    async fn cancel_queued_job_skips_it_and_runs_next() {
        let queue = Arc::new(RoomRunQueue::new());
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let wait = Arc::new(tokio::sync::Mutex::new(Some(wait)));
        let cancelled_ran = Arc::new(AtomicBool::new(false));
        let next_ran = Arc::new(AtomicBool::new(false));

        let first = {
            let queue = queue.clone();
            let wait = wait.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(4, info("甲", true), || async move {
                        let wait = wait.lock().await.take().unwrap();
                        let _ = wait.await;
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        let second = {
            let queue = queue.clone();
            let cancelled_ran = cancelled_ran.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(4, info("乙", true), || async move {
                        cancelled_ran.store(true, Ordering::SeqCst);
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        let queued_id = job_snapshot(&queue, 4)
            .into_iter()
            .find(|job| job.label == "乙")
            .expect("乙应已入队")
            .id;
        assert_eq!(queue.cancel(4, queued_id).await, Ok(()));
        assert!(job_snapshot(&queue, 4).iter().all(|job| job.label != "乙"));

        let third = {
            let queue = queue.clone();
            let next_ran = next_ran.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(4, info("丙", true), || async move {
                        next_ran.store(true, Ordering::SeqCst);
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;

        release.send(()).unwrap();
        first.await.unwrap().unwrap();
        assert_eq!(second.await.unwrap(), None);
        third.await.unwrap().unwrap();
        assert!(!cancelled_ran.load(Ordering::SeqCst), "已取消任务的 job 不能执行");
        assert!(next_ran.load(Ordering::SeqCst), "取消不能让后续任务卡住");
        assert!(!queue.is_busy(4));
    }

    #[tokio::test]
    async fn cancel_running_or_non_cancelable_is_rejected() {
        let queue = Arc::new(RoomRunQueue::new());
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let wait = Arc::new(tokio::sync::Mutex::new(Some(wait)));

        let first = {
            let queue = queue.clone();
            let wait = wait.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(5, info("运行中", true), || async move {
                        let wait = wait.lock().await.take().unwrap();
                        let _ = wait.await;
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        let running_id = job_snapshot(&queue, 5)[0].id;
        assert_eq!(
            queue.cancel(5, running_id).await,
            Err(QueueCancelError::Running),
            "运行中不能从队列取消"
        );

        let second = {
            let queue = queue.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(5, info("讨论", false), || async {})
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        let queued_id = job_snapshot(&queue, 5)
            .into_iter()
            .find(|job| job.label == "讨论")
            .unwrap()
            .id;
        assert_eq!(
            queue.cancel(5, queued_id).await,
            Err(QueueCancelError::NotCancelable)
        );
        assert_eq!(
            queue.cancel(5, 9999).await,
            Err(QueueCancelError::NotFound)
        );
        assert_eq!(queue.cancel(99, 1).await, Err(QueueCancelError::NotFound));

        release.send(()).unwrap();
        first.await.unwrap().unwrap();
        second.await.unwrap().unwrap();
        assert!(job_snapshot(&queue, 5).is_empty());
    }

    #[test]
    fn job_kind_round_trips_and_limits_persistence() {
        for kind in [
            QueueJobKind::Chat,
            QueueJobKind::Moderator,
            QueueJobKind::Discussion,
            QueueJobKind::Collaboration,
            QueueJobKind::Task,
        ] {
            assert_eq!(QueueJobKind::parse(kind.as_str()), Some(kind));
            assert_eq!(
                kind.is_persistable(),
                matches!(kind, QueueJobKind::Chat | QueueJobKind::Moderator)
            );
        }
        assert_eq!(QueueJobKind::parse("unknown"), None);
    }

    #[tokio::test]
    async fn pause_holds_jobs_until_resume() {
        let queue = Arc::new(RoomRunQueue::new());
        queue.set_paused(6, true).await.unwrap();

        let ran = Arc::new(AtomicBool::new(false));
        let job = {
            let queue = queue.clone();
            let ran = ran.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(6, info("甲", true), || async move {
                        ran.store(true, Ordering::SeqCst);
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;

        assert!(!ran.load(Ordering::SeqCst), "暂停期间不能启动任务");
        let snapshot = queue.snapshot(6);
        assert!(snapshot.paused);
        assert_eq!(snapshot.jobs[0].state, QueueJobState::Waiting);
        assert_eq!(snapshot.jobs[0].position, 1);
        assert!(queue.is_busy(6));

        queue.set_paused(6, false).await.unwrap();
        job.await.unwrap().unwrap();
        assert!(ran.load(Ordering::SeqCst));
        assert!(!queue.snapshot(6).paused);
        assert!(job_snapshot(&queue, 6).is_empty());
    }

    #[tokio::test]
    async fn cancel_while_paused_releases_room_lock_for_next_job() {
        let queue = Arc::new(RoomRunQueue::new());
        queue.set_paused(7, true).await.unwrap();

        let first = {
            let queue = queue.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(7, info("甲", true), || async {})
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        let second_ran = Arc::new(AtomicBool::new(false));
        let second = {
            let queue = queue.clone();
            let second_ran = second_ran.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(7, info("乙", true), || async move {
                        second_ran.store(true, Ordering::SeqCst);
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;

        let first_id = job_snapshot(&queue, 7)
            .into_iter()
            .find(|job| job.label == "甲")
            .expect("甲应持有房间锁等待暂停")
            .id;
        queue.cancel(7, first_id).await.unwrap();
        // 被取消的等待者应释放房间锁，让乙排到闸门前而不是卡死。
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!second_ran.load(Ordering::SeqCst));

        queue.set_paused(7, false).await.unwrap();
        assert_eq!(first.await.unwrap(), None);
        second.await.unwrap().unwrap();
        assert!(second_ran.load(Ordering::SeqCst));
        assert!(job_snapshot(&queue, 7).is_empty());
    }

    #[tokio::test]
    async fn promote_moves_job_to_front_and_reports_errors() {
        let queue = Arc::new(RoomRunQueue::new());
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let wait = Arc::new(tokio::sync::Mutex::new(Some(wait)));
        let ran: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));

        let first = {
            let queue = queue.clone();
            let wait = wait.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(8, info("甲", true), || async move {
                        let wait = wait.lock().await.take().unwrap();
                        let _ = wait.await;
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;

        let mut handles = Vec::new();
        for label in ["乙", "丙"] {
            let queue = queue.clone();
            let ran = ran.clone();
            handles.push(tokio::spawn(async move {
                queue
                    .enqueue_managed(8, info(label, true), || async move {
                        ran.lock().unwrap().push(label);
                    })
                    .await
            }));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let jobs = job_snapshot(&queue, 8);
        let running_id = jobs.iter().find(|job| job.label == "甲").unwrap().id;
        let third_id = jobs.iter().find(|job| job.label == "丙").unwrap().id;
        assert_eq!(
            queue.promote(8, running_id).await,
            Err(QueueCancelError::Running),
            "运行中任务不能插队"
        );
        assert_eq!(
            queue.promote(8, 9999).await,
            Err(QueueCancelError::NotFound)
        );

        queue.promote(8, third_id).await.unwrap();
        let labels: Vec<String> = job_snapshot(&queue, 8)
            .into_iter()
            .filter(|job| job.state == QueueJobState::Waiting)
            .map(|job| job.label)
            .collect();
        assert_eq!(labels, ["丙", "乙"], "插队后应按新顺序排列");
        assert_eq!(
            queue.promote(8, third_id).await,
            Ok(()),
            "已是队首时插队幂等"
        );

        release.send(()).unwrap();
        first.await.unwrap().unwrap();
        for handle in handles {
            handle.await.unwrap().unwrap();
        }
        assert_eq!(*ran.lock().unwrap(), ["丙", "乙"], "插队改变实际启动顺序");
    }

    #[tokio::test]
    async fn snapshot_exposes_source_message_id() {
        let queue = Arc::new(RoomRunQueue::new());
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let wait = Arc::new(tokio::sync::Mutex::new(Some(wait)));

        let job = {
            let queue = queue.clone();
            let wait = wait.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(
                        9,
                        QueueJobInfo {
                            message_id: Some(42),
                            ..info("甲", true)
                        },
                        || async move {
                            let wait = wait.lock().await.take().unwrap();
                            let _ = wait.await;
                        },
                    )
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(job_snapshot(&queue, 9)[0].message_id, Some(42));

        release.send(()).unwrap();
        job.await.unwrap().unwrap();
    }

    async fn wait_until<F: Fn() -> bool>(predicate: F) {
        for _ in 0..200 {
            if predicate() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("条件未在超时内满足");
    }

    #[tokio::test]
    async fn terminal_states_retained_and_new_batch_clears() {
        let queue = Arc::new(RoomRunQueue::new());

        // 成功任务：结果槽写 Done，快照保留结束时间与批次定位。
        let outcome = Arc::new(Mutex::new(None));
        let slot = outcome.clone();
        let mut first = info("甲", true);
        first.batch = Some(QueueBatchRef {
            batch_id: 7,
            index: 1,
            total: 2,
        });
        first.outcome = Some(outcome.clone());
        queue
            .enqueue_managed(12, first, move || async move {
                *slot.lock().unwrap() = Some(QueueJobOutcome {
                    state: QueueJobState::Done,
                    error: None,
                });
            })
            .await;
        let jobs = job_snapshot(&queue, 12);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].state, QueueJobState::Done);
        assert!(jobs[0].finished_at.is_some());
        assert_eq!(jobs[0].position, 0);
        assert_eq!(jobs[0].batch_id, Some(7));
        assert_eq!(jobs[0].batch_index, Some(1));
        assert_eq!(jobs[0].batch_total, Some(2));
        assert!(jobs[0].error.is_none());

        // 失败任务：结果槽把失败摘要写进快照；同批次保留已完成卡。
        let outcome = Arc::new(Mutex::new(None));
        let slot = outcome.clone();
        let mut second = info("乙", true);
        second.batch = Some(QueueBatchRef {
            batch_id: 7,
            index: 2,
            total: 2,
        });
        second.outcome = Some(outcome.clone());
        queue
            .enqueue_managed(12, second, move || async move {
                *slot.lock().unwrap() = Some(QueueJobOutcome {
                    state: QueueJobState::Failed,
                    error: Some("模型不可用".to_string()),
                });
            })
            .await;
        let jobs = job_snapshot(&queue, 12);
        assert_eq!(jobs.len(), 2);
        let failed = jobs.iter().find(|job| job.label == "乙").unwrap();
        assert_eq!(failed.state, QueueJobState::Failed);
        assert_eq!(failed.error.as_deref(), Some("模型不可用"));

        // 新批次入队：清理上一批终态。
        queue.set_paused(12, true).await.unwrap();
        let outcome = Arc::new(Mutex::new(None));
        let slot = outcome.clone();
        let mut third = info("丙", true);
        third.batch = Some(QueueBatchRef {
            batch_id: 8,
            index: 1,
            total: 1,
        });
        third.outcome = Some(outcome.clone());
        let pending = {
            let queue = queue.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(12, third, move || async move {
                        *slot.lock().unwrap() = Some(QueueJobOutcome {
                            state: QueueJobState::Done,
                            error: None,
                        });
                    })
                    .await
            })
        };
        wait_until(|| {
            let jobs = job_snapshot(&queue, 12);
            jobs.len() == 1 && jobs[0].label == "丙"
        })
        .await;
        queue.set_paused(12, false).await.unwrap();
        pending.await.unwrap().unwrap();
        let jobs = job_snapshot(&queue, 12);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].state, QueueJobState::Done);

        // 无结果槽的编排任务结束后继续直接移除。
        let mut plain = info("讨论", false);
        plain.kind = QueueJobKind::Discussion;
        queue.enqueue_managed(12, plain, || async {}).await;
        assert_eq!(
            job_snapshot(&queue, 12).len(),
            1,
            "无结果槽任务不保留终态"
        );
    }

    #[tokio::test]
    async fn step_releases_one_job_and_keeps_pause() {
        let queue = Arc::new(RoomRunQueue::new());
        let ran = Arc::new(Mutex::new(Vec::new()));
        queue.set_paused(13, true).await.unwrap();
        let mut handles = Vec::new();
        for label in ["甲", "乙", "丙"] {
            let queue = queue.clone();
            let ran = ran.clone();
            let label = label.to_string();
            handles.push(tokio::spawn(async move {
                queue
                    .enqueue_managed(13, info(&label, true), move || async move {
                        ran.lock().unwrap().push(label);
                    })
                    .await
            }));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            job_snapshot(&queue, 13)
                .iter()
                .filter(|job| job.state == QueueJobState::Waiting)
                .count(),
            3
        );

        // 一次 step 只启动一条，且队列保持暂停。
        queue.step(13).await.unwrap();
        wait_until(|| ran.lock().unwrap().len() == 1).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(*ran.lock().unwrap(), ["甲"]);
        assert!(queue.snapshot(13).paused, "逐条放行后保持暂停");
        assert_eq!(
            job_snapshot(&queue, 13)
                .iter()
                .filter(|job| job.state == QueueJobState::Waiting)
                .count(),
            2
        );

        queue.step(13).await.unwrap();
        wait_until(|| ran.lock().unwrap().len() == 2).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(*ran.lock().unwrap(), ["甲", "乙"]);

        queue.step(13).await.unwrap();
        for handle in handles {
            handle.await.unwrap().unwrap();
        }
        assert_eq!(*ran.lock().unwrap(), ["甲", "乙", "丙"]);
        assert!(queue.snapshot(13).paused, "全部放行后也不自动恢复");
    }

    #[tokio::test]
    async fn step_after_promote_releases_new_head() {
        let queue = Arc::new(RoomRunQueue::new());
        let ran = Arc::new(Mutex::new(Vec::new()));
        queue.set_paused(16, true).await.unwrap();
        let mut handles = Vec::new();
        for label in ["甲", "乙"] {
            let queue = queue.clone();
            let ran = ran.clone();
            let label = label.to_string();
            handles.push(tokio::spawn(async move {
                queue
                    .enqueue_managed(16, info(&label, true), move || async move {
                        ran.lock().unwrap().push(label);
                    })
                    .await
            }));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        wait_until(|| job_snapshot(&queue, 16).len() == 2).await;
        let second_id = job_snapshot(&queue, 16)
            .iter()
            .find(|job| job.label == "乙")
            .unwrap()
            .id;

        // 旧队首停在暂停闸门后把乙插到队首：预算必须留给新的队首，
        // 否则 step 会返回成功却一条都不启动。
        queue.promote(16, second_id).await.unwrap();
        queue.step(16).await.unwrap();
        wait_until(|| ran.lock().unwrap().len() == 1).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(*ran.lock().unwrap(), ["乙"], "预算应被新的队首消费");
        assert!(queue.snapshot(16).paused, "逐条放行后保持暂停");

        queue.stop_all(16).await.unwrap();
        for handle in handles {
            // 被停止的等待任务按约定从快照移除，enqueue 返回 None。
            handle.await.unwrap();
        }
    }

    #[tokio::test]
    async fn stop_all_cancels_waiting_and_keeps_finished() {
        let queue = Arc::new(RoomRunQueue::new());
        let outcome = Arc::new(Mutex::new(None));
        let slot = outcome.clone();
        let mut done = info("甲", true);
        done.batch = Some(QueueBatchRef {
            batch_id: 9,
            index: 1,
            total: 2,
        });
        done.outcome = Some(outcome.clone());
        queue
            .enqueue_managed(14, done, move || async move {
                *slot.lock().unwrap() = Some(QueueJobOutcome {
                    state: QueueJobState::Done,
                    error: None,
                });
            })
            .await;

        // 暂停后入队同批次的聊天任务与无结果槽的讨论任务。
        queue.set_paused(14, true).await.unwrap();
        let outcome = Arc::new(Mutex::new(None));
        let slot = outcome.clone();
        let mut kept = info("乙", true);
        kept.batch = Some(QueueBatchRef {
            batch_id: 9,
            index: 2,
            total: 2,
        });
        kept.outcome = Some(outcome.clone());
        let kept_handle = {
            let queue = queue.clone();
            tokio::spawn(async move {
                queue
                    .enqueue_managed(14, kept, move || async move {
                        *slot.lock().unwrap() = Some(QueueJobOutcome {
                            state: QueueJobState::Done,
                            error: None,
                        });
                    })
                    .await
            })
        };
        let plain_handle = {
            let queue = queue.clone();
            tokio::spawn(async move {
                let mut plain = info("讨论", false);
                plain.kind = QueueJobKind::Discussion;
                queue.enqueue_managed(14, plain, || async {}).await
            })
        };
        wait_until(|| job_snapshot(&queue, 14).len() == 3).await;

        let snapshot = queue.stop_all(14).await.unwrap();
        assert!(!snapshot.paused, "停止全部取消暂停");
        assert!(snapshot
            .jobs
            .iter()
            .all(|job| job.state != QueueJobState::Waiting));
        assert_eq!(snapshot.jobs.len(), 2, "无结果槽任务离开快照");
        assert!(snapshot
            .jobs
            .iter()
            .any(|job| job.label == "甲" && job.state == QueueJobState::Done));
        assert!(snapshot
            .jobs
            .iter()
            .any(|job| job.label == "乙" && job.state == QueueJobState::Cancelled));

        kept_handle.await.unwrap();
        plain_handle.await.unwrap();
        let jobs = job_snapshot(&queue, 14);
        assert_eq!(jobs.len(), 2);
        assert!(jobs.iter().all(|job| !job.state.is_active()));
    }

    #[tokio::test]
    async fn move_job_reorders_waiting_and_reports_errors() {
        let queue = Arc::new(RoomRunQueue::new());
        let ran = Arc::new(Mutex::new(Vec::new()));
        queue.set_paused(15, true).await.unwrap();
        let mut handles = Vec::new();
        for label in ["甲", "乙", "丙"] {
            let queue = queue.clone();
            let ran = ran.clone();
            let label = label.to_string();
            handles.push(tokio::spawn(async move {
                queue
                    .enqueue_managed(15, info(&label, true), move || async move {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        ran.lock().unwrap().push(label);
                    })
                    .await
            }));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let jobs = job_snapshot(&queue, 15);
        let third_id = jobs.iter().find(|job| job.label == "丙").unwrap().id;

        queue
            .move_job(15, third_id, QueueMoveDirection::Up)
            .await
            .unwrap();
        let labels = |queue: &RoomRunQueue| -> Vec<String> {
            job_snapshot(queue, 15)
                .into_iter()
                .filter(|job| job.state == QueueJobState::Waiting)
                .map(|job| job.label)
                .collect()
        };
        assert_eq!(labels(&queue), ["甲", "丙", "乙"]);
        queue
            .move_job(15, third_id, QueueMoveDirection::Down)
            .await
            .unwrap();
        assert_eq!(labels(&queue), ["甲", "乙", "丙"]);

        // 端点幂等。
        let first_id = jobs.iter().find(|job| job.label == "甲").unwrap().id;
        queue
            .move_job(15, first_id, QueueMoveDirection::Up)
            .await
            .unwrap();
        assert_eq!(labels(&queue), ["甲", "乙", "丙"]);
        // 保留上移丙的结果，用于验证实际启动顺序。
        queue
            .move_job(15, third_id, QueueMoveDirection::Up)
            .await
            .unwrap();
        assert_eq!(labels(&queue), ["甲", "丙", "乙"]);

        // 运行中、无结果槽的非聊天任务与终态任务分别返回既有错误。
        // 运行中不能调整顺序。
        queue.step(15).await.unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
        let running_id = job_snapshot(&queue, 15)
            .iter()
            .find(|job| job.state == QueueJobState::Running)
            .map(|job| job.id)
            .expect("任务应处于运行中");
        assert_eq!(
            queue
                .move_job(15, running_id, QueueMoveDirection::Down)
                .await,
            Err(QueueCancelError::Running)
        );
        assert_eq!(
            queue.move_job(15, 9999, QueueMoveDirection::Up).await,
            Err(QueueCancelError::NotFound)
        );

        // 放行其余任务完成；完成后的终态不再接受调整。
        queue.step(15).await.unwrap();
        queue.step(15).await.unwrap();
        for handle in handles {
            handle.await.unwrap().unwrap();
        }
        assert_eq!(
            *ran.lock().unwrap(),
            ["甲", "丙", "乙"],
            "上移/下移改变实际启动顺序"
        );
    }
}
