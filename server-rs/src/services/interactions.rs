//! 运行级人工交互登记：适配器等待决策，HTTP 接口提交决策。
//!
//! 内存登记仍是运行期权威；注入 `InteractionStore` 后，请求、应答、超时、
//! 运行结束与进程重启五个时点同步落库，供跨端查询与无主重试。
//! 状态迁移使用 `WHERE status = 'pending'` 条件更新，先到者生效。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::oneshot;

use crate::domain::interaction::{
    InteractionBroker, InteractionDecision, InteractionFuture, InteractionKind, InteractionRecord,
    InteractionRequest, InteractionStatus,
};
use crate::domain::room::RoomPermissionMode;
use crate::error::{AppError, AppResult};
use crate::store::InteractionStore;

/// 单个进程内的交互登记表；由 `AppState` 持有，`ChatService` 按运行取句柄。
#[derive(Default)]
pub struct InteractionHub {
    pending: Mutex<HashMap<u64, PendingEntry>>,
    /// 内部登记键；请求自身的 id 只用于对外展示与匹配，可能跨运行重复。
    next_token: AtomicU64,
    /// 未装配时为纯内存模式（测试与无数据库场景）。
    store: Option<InteractionStore>,
    /// 房间最新权限模式；运行中的适配器与审批登记共享同一单元，支持即时切换。
    room_modes: Mutex<HashMap<i64, Arc<AtomicU8>>>,
}

struct PendingEntry {
    room_id: i64,
    run_id: i64,
    request: InteractionRequest,
    /// 持久化行 id；存储写入在 future 首次轮询时完成。
    row_id: Option<i64>,
    responder: oneshot::Sender<InteractionDecision>,
}

impl InteractionHub {
    /// 注入持久化层；装配后所有状态迁移同步落库。
    pub fn with_store(store: InteractionStore) -> Self {
        Self {
            pending: Mutex::new(HashMap::new()),
            next_token: AtomicU64::new(0),
            store: Some(store),
            room_modes: Mutex::new(HashMap::new()),
        }
    }

    /// 记录房间的最新权限模式；已有运行句柄会立即读到新值。
    pub fn sync_room_permission_mode(&self, room_id: i64, mode: RoomPermissionMode) {
        let cell = self.mode_cell(room_id);
        cell.store(encode_permission_mode(mode), Ordering::Relaxed);
    }

    /// 权限模式切换后同步运行期状态：更新实时模式，并按新策略自动处理待审批。
    pub async fn apply_room_permission_mode(&self, room_id: i64, mode: RoomPermissionMode) {
        self.sync_room_permission_mode(room_id, mode);
        let entries = {
            let mut pending = self.lock();
            let tokens: Vec<u64> = pending
                .iter()
                .filter(|(_, entry)| entry.room_id == room_id)
                .map(|(token, _)| *token)
                .collect();
            let mut removed = Vec::new();
            for token in tokens {
                let Some(entry) = pending.get(&token) else {
                    continue;
                };
                let Some(decision) = auto_permission_decision(&entry.request, mode) else {
                    continue;
                };
                let entry = pending.remove(&token).expect("刚确认存在的登记项");
                removed.push((entry, decision));
            }
            removed
        };
        for (entry, decision) in entries {
            if let (Some(store), Some(row_id)) = (&self.store, entry.row_id) {
                if let Err(error) = store
                    .resolve_pending(row_id, decision_status(&decision), Some(&decision))
                    .await
                {
                    tracing::warn!(
                        error = %error,
                        row_id,
                        "自动处理待审批时持久化失败"
                    );
                }
            }
            let _ = entry.responder.send(decision);
        }
    }

    /// 为一次运行创建交互句柄；适配器通过它请求人工决策。
    pub fn begin(self: &Arc<Self>, room_id: i64, run_id: i64) -> RunInteractions {
        RunInteractions {
            hub: Arc::clone(self),
            room_id,
            run_id,
            mode: self.mode_cell(room_id),
        }
    }

    fn mode_cell(&self, room_id: i64) -> Arc<AtomicU8> {
        let mut modes = self
            .room_modes
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        Arc::clone(
            modes
                .entry(room_id)
                .or_insert_with(|| Arc::new(AtomicU8::new(encode_permission_mode(RoomPermissionMode::Auto)))),
        )
    }

    /// 登记请求并等待决策；超时、运行结束或通道关闭都按取消处理。
    pub fn register(
        &self,
        room_id: i64,
        run_id: i64,
        request: InteractionRequest,
    ) -> InteractionFuture<'_> {
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        let (responder, receiver) = oneshot::channel();
        self.lock().insert(
            token,
            PendingEntry {
                room_id,
                run_id,
                request: request.clone(),
                row_id: None,
                responder,
            },
        );
        Box::pin(async move {
            let row_id = match &self.store {
                Some(store) => match store.insert_pending(room_id, run_id, &request).await {
                    Ok(row_id) => Some(row_id),
                    Err(error) => {
                        self.lock().remove(&token);
                        return Err(error);
                    }
                },
                None => None,
            };
            // 写入期间运行可能已收尾：补一次 orphan 化，避免留下 pending 行。
            let still_registered = {
                let mut pending = self.lock();
                match pending.get_mut(&token) {
                    Some(entry) => {
                        entry.row_id = row_id;
                        true
                    }
                    None => false,
                }
            };
            if !still_registered {
                // 已应答的请求会先移除登记再发送决策；先取回缓冲的决策，
                // 再按真实结局落库，不能把已决结果误判成运行收尾。
                let decision = match receiver.await {
                    Ok(decision) => decision,
                    Err(_) => InteractionDecision::Cancelled,
                };
                if let (Some(store), Some(row_id)) = (&self.store, row_id) {
                    let status = if matches!(decision, InteractionDecision::Cancelled) {
                        InteractionStatus::Cancelled
                    } else {
                        InteractionStatus::Resolved
                    };
                    store
                        .resolve_pending(row_id, status, Some(&decision))
                        .await?;
                }
                return Ok(decision);
            }

            let wait = (request.expires_at - now_ms()).max(0) as u64;
            let outcome = tokio::time::timeout(Duration::from_millis(wait), receiver).await;
            let (decision, timed_out) = match outcome {
                Ok(Ok(decision)) => (decision, false),
                Ok(Err(_)) => (InteractionDecision::Cancelled, false),
                Err(_) => (InteractionDecision::Cancelled, true),
            };
            let won = self.lock().remove(&token).is_some();
            if won && timed_out {
                if let (Some(store), Some(row_id)) = (&self.store, row_id) {
                    store.mark_expired(row_id).await?;
                }
            }
            Ok(decision)
        })
    }

    /// 某次运行仍在等待的交互，按登记顺序返回。
    pub fn list(&self, room_id: i64, run_id: i64) -> Vec<InteractionRequest> {
        let pending = self.lock();
        let mut entries: Vec<(u64, InteractionRequest)> = pending
            .iter()
            .filter(|(_, entry)| entry.room_id == room_id && entry.run_id == run_id)
            .map(|(token, entry)| (*token, entry.request.clone()))
            .collect();
        entries.sort_by_key(|(token, _)| *token);
        entries.into_iter().map(|(_, request)| request).collect()
    }

    /// 提交决策；未知或已处理的交互返回 409，未知选项返回 400。
    ///
    /// 先查内存登记（适配器审批），未命中再回落到持久化层（`moon ask`
    /// 创建的外部提问）。两条路径都使用条件更新，先到者生效。
    pub async fn resolve(
        &self,
        room_id: i64,
        run_id: i64,
        interaction_id: &str,
        decision: InteractionDecision,
    ) -> AppResult<()> {
        let token = {
            let pending = self.lock();
            pending
                .iter()
                .find(|(_, entry)| {
                    entry.room_id == room_id
                        && entry.run_id == run_id
                        && entry.request.id == interaction_id
                })
                .map(|(token, _)| *token)
        };
        if let Some(token) = token {
            let (entry, status) = {
                let mut pending = self.lock();
                if let InteractionDecision::Selected { option_id } = &decision {
                    let options = &pending[&token].request.options;
                    if !options.iter().any(|option| &option.id == option_id) {
                        return Err(AppError::validation(format!(
                            "未知的审批选项：{option_id}"
                        )));
                    }
                }
                let entry = pending
                    .remove(&token)
                    .expect("刚找到的登记项必须仍然存在");
                (entry, decision_status(&decision))
            };
            if let Some(row_id) = entry.row_id {
                if let Some(store) = &self.store {
                    if !store
                        .resolve_pending(row_id, status, Some(&decision))
                        .await?
                    {
                        return Err(AppError::constraint("该审批已处理或不存在"));
                    }
                }
            }
            let _ = entry.responder.send(decision);
            return Ok(());
        }

        // 外部提问：没有内存登记，只存在于持久化层。
        let Some(store) = &self.store else {
            return Err(AppError::constraint("该审批已处理或不存在"));
        };
        let Some(record) = store
            .get_by_request(room_id, run_id, interaction_id)
            .await?
        else {
            return Err(AppError::constraint("该审批已处理或不存在"));
        };
        if record.status != InteractionStatus::Pending {
            return Err(AppError::constraint("该审批已处理或不存在"));
        }
        if let InteractionDecision::Selected { option_id } = &decision {
            if !record
                .request
                .options
                .iter()
                .any(|option| &option.id == option_id)
            {
                return Err(AppError::validation(format!(
                    "未知的审批选项：{option_id}"
                )));
            }
        }
        let status = decision_status(&decision);
        if !store
            .resolve_pending_by_request(
                room_id,
                run_id,
                interaction_id,
                status,
                Some(&decision),
            )
            .await?
        {
            return Err(AppError::constraint("该审批已处理或不存在"));
        }
        Ok(())
    }

    /// 登记一次外部提问（`moon ask`）；没有持久化层时拒绝。
    pub async fn create_question(
        &self,
        room_id: i64,
        run_id: i64,
        request: InteractionRequest,
    ) -> AppResult<i64> {
        let Some(store) = &self.store else {
            return Err(AppError::constraint("当前服务未启用交互持久化"));
        };
        store.insert_pending(room_id, run_id, &request).await
    }

    /// 读取外部提问；pending 且已过期时惰性标记为 expired。
    pub async fn question(
        &self,
        room_id: i64,
        run_id: i64,
        request_id: &str,
    ) -> AppResult<Option<InteractionRecord>> {
        let Some(store) = &self.store else {
            return Ok(None);
        };
        let Some(record) = store
            .get_by_request(room_id, run_id, request_id)
            .await?
        else {
            return Ok(None);
        };
        if record.status == InteractionStatus::Pending
            && record.request.expires_at <= now_ms()
        {
            if store.mark_expired(record.id).await? {
                return Ok(Some(InteractionRecord {
                    status: InteractionStatus::Expired,
                    resolved_at: Some(now_ms()),
                    ..record
                }));
            }
            return store.get_by_request(room_id, run_id, request_id).await;
        }
        Ok(Some(record))
    }

    /// 运行收尾：移除该运行的全部待审批并落库为 orphaned，返回被改记录。
    pub async fn finish_run(
        &self,
        room_id: i64,
        run_id: i64,
    ) -> AppResult<Vec<InteractionRecord>> {
        let entries = {
            let mut pending = self.lock();
            let tokens: Vec<u64> = pending
                .iter()
                .filter(|(_, entry)| entry.room_id == room_id && entry.run_id == run_id)
                .map(|(token, _)| *token)
                .collect();
            let mut entries = Vec::with_capacity(tokens.len());
            for token in tokens {
                if let Some(entry) = pending.remove(&token) {
                    entries.push(entry);
                }
            }
            entries
        };
        for entry in entries {
            let _ = entry.responder.send(InteractionDecision::Cancelled);
        }
        match &self.store {
            Some(store) => store.mark_orphaned(room_id, run_id).await,
            None => Ok(Vec::new()),
        }
    }

    /// 房间级只读查询；未装配存储时返回空列表。
    pub async fn list_room(
        &self,
        room_id: i64,
        statuses: &[InteractionStatus],
    ) -> AppResult<Vec<InteractionRecord>> {
        match &self.store {
            Some(store) => store.list(room_id, statuses).await,
            None => Ok(Vec::new()),
        }
    }

    /// 房间内按行 id 读取；跨房间与不存在都返回 `None`。
    pub async fn get(
        &self,
        room_id: i64,
        id: i64,
    ) -> AppResult<Option<InteractionRecord>> {
        match &self.store {
            Some(store) => store.get_in_room(room_id, id).await,
            None => Ok(None),
        }
    }

    /// 放弃无主/过期/取消的交互；状态不符或已被放弃返回 false。
    pub async fn abandon(&self, id: i64) -> AppResult<bool> {
        match &self.store {
            Some(store) => store.abandon(id).await,
            None => Ok(false),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u64, PendingEntry>> {
        self.pending
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

/// 单次运行持有的交互句柄；实现适配器使用的 broker。
#[derive(Clone)]
pub struct RunInteractions {
    hub: Arc<InteractionHub>,
    room_id: i64,
    run_id: i64,
    mode: Arc<AtomicU8>,
}

impl RunInteractions {
    /// 运行结束清理；重复调用安全，返回被 orphan 化的记录供广播。
    pub async fn finish(&self) -> AppResult<Vec<InteractionRecord>> {
        self.hub.finish_run(self.room_id, self.run_id).await
    }
}

impl InteractionBroker for RunInteractions {
    fn request(&self, request: InteractionRequest) -> InteractionFuture<'_> {
        if request.kind == InteractionKind::Permission {
            let mode = decode_permission_mode(self.mode.load(Ordering::Relaxed));
            if let Some(decision) = auto_permission_decision(&request, mode) {
                return Box::pin(async move { Ok(decision) });
            }
        }
        self.hub.register(self.room_id, self.run_id, request)
    }

    fn current_permission_mode(&self) -> Option<RoomPermissionMode> {
        Some(decode_permission_mode(self.mode.load(Ordering::Relaxed)))
    }
}

fn encode_permission_mode(mode: RoomPermissionMode) -> u8 {
    match mode {
        RoomPermissionMode::Plan => 0,
        RoomPermissionMode::Auto => 1,
        RoomPermissionMode::Full => 2,
    }
}

fn decode_permission_mode(value: u8) -> RoomPermissionMode {
    match value {
        0 => RoomPermissionMode::Plan,
        2 => RoomPermissionMode::Full,
        _ => RoomPermissionMode::Auto,
    }
}

/// 非自主模式下自动决定权限审批；自主模式返回 `None` 交给用户。
fn auto_permission_decision(
    request: &InteractionRequest,
    mode: RoomPermissionMode,
) -> Option<InteractionDecision> {
    if request.kind != InteractionKind::Permission {
        return None;
    }
    match mode {
        RoomPermissionMode::Auto => None,
        RoomPermissionMode::Full => Some(
            request
                .options
                .iter()
                .find(|option| option.id == "allow_always" || option.kind == "allow_always")
                .or_else(|| {
                    request
                        .options
                        .iter()
                        .find(|option| option.id == "allow_once" || option.kind == "allow_once")
                })
                .or_else(|| {
                    request.options.iter().find(|option| {
                        option.kind.starts_with("allow") || option.id == "allow"
                    })
                })
                .map(|option| InteractionDecision::selected(option.id.clone()))
                .unwrap_or(InteractionDecision::Declined),
        ),
        RoomPermissionMode::Plan => Some(
            request
                .options
                .iter()
                .find(|option| {
                    option.id == "deny"
                        || option.kind == "deny"
                        || option.kind == "reject_once"
                        || option.kind == "reject_always"
                })
                .map(|option| InteractionDecision::selected(option.id.clone()))
                .unwrap_or(InteractionDecision::Declined),
        ),
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn decision_status(decision: &InteractionDecision) -> InteractionStatus {
    match decision {
        InteractionDecision::Cancelled => InteractionStatus::Cancelled,
        InteractionDecision::Selected { .. }
        | InteractionDecision::Answered { .. }
        | InteractionDecision::Declined => InteractionStatus::Resolved,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::domain::interaction::{default_expires_at, InteractionKind, InteractionOption};

    fn request(id: &str) -> InteractionRequest {
        InteractionRequest {
            id: id.to_string(),
            kind: InteractionKind::Permission,
            title: "Bash 请求授权".to_string(),
            detail: None,
            options: vec![
                InteractionOption {
                    id: "allow_once".to_string(),
                    label: "允许一次".to_string(),
                    description: None,
                    kind: "allow_once".to_string(),
                },
                InteractionOption {
                    id: "allow_always".to_string(),
                    label: "始终允许".to_string(),
                    description: None,
                    kind: "allow_always".to_string(),
                },
                InteractionOption {
                    id: "deny".to_string(),
                    label: "拒绝".to_string(),
                    description: None,
                    kind: "deny".to_string(),
                },
            ],
            expires_at: default_expires_at(),
        }
    }

    fn question(id: &str) -> InteractionRequest {
        InteractionRequest {
            kind: InteractionKind::Question,
            ..request(id)
        }
    }

    async fn store() -> InteractionStore {
        let db = Db::open_in_memory().await.expect("in-memory db");
        sqlx::raw_sql(
            "INSERT INTO agents (id, name, persona, harness, created_at)
             VALUES (1, '成员', '人设', 'fake', 1);
             INSERT INTO rooms (id, name, workspace_dir, created_at)
             VALUES (1, '房间', 'E:/tmp/room', 1);
             INSERT INTO agent_runs (id, room_id, agent_id, status, prompt, created_at)
             VALUES (1, 1, 1, 'running', '任务', 1);",
        )
        .execute(db.pool())
        .await
        .expect("fixture");
        InteractionStore::new(db)
    }

    #[tokio::test]
    async fn resolves_pending_request() {
        let hub = Arc::new(InteractionHub::default());
        let run = hub.begin(1, 10);
        let future = run.request(request("perm-1"));
        assert_eq!(hub.list(1, 10).len(), 1);
        hub.resolve(1, 10, "perm-1", InteractionDecision::selected("allow_once"))
            .await
            .unwrap();
        assert_eq!(
            future.await.unwrap(),
            InteractionDecision::selected("allow_once")
        );
        assert!(hub.list(1, 10).is_empty());
    }

    #[tokio::test]
    async fn rejects_unknown_or_repeated_resolution() {
        let hub = Arc::new(InteractionHub::default());
        let run = hub.begin(1, 10);
        let future = run.request(request("perm-1"));
        hub.resolve(1, 10, "perm-1", InteractionDecision::Cancelled)
            .await
            .unwrap();
        let _ = future.await.unwrap();
        let error = hub
            .resolve(1, 10, "perm-1", InteractionDecision::Cancelled)
            .await
            .expect_err("重复应答必须失败");
        assert_eq!(error.code, crate::error::ErrorCode::ConstraintViolation);
        let unknown = hub
            .resolve(1, 10, "missing", InteractionDecision::Cancelled)
            .await
            .expect_err("未知交互必须失败");
        assert_eq!(unknown.code, crate::error::ErrorCode::ConstraintViolation);
    }

    #[tokio::test]
    async fn unknown_option_is_rejected_by_existing_request() {
        let hub = Arc::new(InteractionHub::default());
        let run = hub.begin(1, 10);
        let future = run.request(request("perm-1"));
        let error = hub
            .resolve(1, 10, "perm-1", InteractionDecision::selected("bogus"))
            .await
            .expect_err("未知选项必须失败");
        assert_eq!(error.code, crate::error::ErrorCode::ValidationFailed);
        hub.resolve(1, 10, "perm-1", InteractionDecision::Cancelled)
            .await
            .unwrap();
        assert_eq!(future.await.unwrap(), InteractionDecision::Cancelled);
    }

    #[tokio::test]
    async fn finish_run_cancels_pending() {
        let hub = Arc::new(InteractionHub::default());
        let run = hub.begin(1, 10);
        let future = run.request(request("perm-1"));
        run.finish().await.unwrap();
        assert_eq!(future.await.unwrap(), InteractionDecision::Cancelled);
        assert!(hub.list(1, 10).is_empty());
    }

    #[tokio::test]
    async fn expired_request_cancels_without_response() {
        let hub = Arc::new(InteractionHub::default());
        let run = hub.begin(1, 10);
        let mut expired = request("perm-expired");
        expired.expires_at = now_ms() - 1;
        let future = run.request(expired);
        assert_eq!(future.await.unwrap(), InteractionDecision::Cancelled);
        assert!(hub.list(1, 10).is_empty());
    }

    #[tokio::test]
    async fn runs_are_isolated() {
        let hub = Arc::new(InteractionHub::default());
        let first = hub.begin(1, 10);
        let second = hub.begin(1, 11);
        let first_future = first.request(request("perm-1"));
        let second_future = second.request(request("perm-1"));
        assert_eq!(hub.list(1, 10).len(), 1);
        assert_eq!(hub.list(1, 11).len(), 1);
        hub.resolve(1, 10, "perm-1", InteractionDecision::selected("deny"))
            .await
            .unwrap();
        assert_eq!(first_future.await.unwrap(), InteractionDecision::selected("deny"));
        assert_eq!(hub.list(1, 11).len(), 1, "另一个运行的待审批不受影响");
        hub.resolve(1, 11, "perm-1", InteractionDecision::Cancelled)
            .await
            .unwrap();
        assert_eq!(second_future.await.unwrap(), InteractionDecision::Cancelled);
    }

    /// 让 future 先轮询一次，确保持久化写入完成后再推进状态机。
    async fn poll_once<F: std::future::Future + Unpin>(future: &mut F) {
        tokio::select! {
            _ = future => panic!("审批 future 不应在应答前结束"),
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
        }
    }

    #[tokio::test]
    async fn resolve_persists_decision_once() {
        let store = store().await;
        let hub = Arc::new(InteractionHub::with_store(store.clone()));
        let run = hub.begin(1, 1);
        let mut future = run.request(request("perm-1"));
        poll_once(&mut future).await;

        let pending = store.list(1, &[InteractionStatus::Pending]).await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, 1);

        hub.resolve(1, 1, "perm-1", InteractionDecision::selected("allow_once"))
            .await
            .unwrap();
        assert_eq!(
            future.await.unwrap(),
            InteractionDecision::selected("allow_once")
        );
        let rows = store.list(1, &[InteractionStatus::Resolved]).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].resolved_at.is_some());
        assert!(store.list(1, &[InteractionStatus::Pending]).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn timeout_persists_expired() {
        let store = store().await;
        let hub = Arc::new(InteractionHub::with_store(store.clone()));
        let run = hub.begin(1, 1);
        let mut expired = request("perm-timeout");
        expired.expires_at = now_ms() + 30;
        let mut future = run.request(expired);
        poll_once(&mut future).await;
        assert_eq!(future.await.unwrap(), InteractionDecision::Cancelled);
        let rows = store.list(1, &[InteractionStatus::Expired]).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].request.id, "perm-timeout");
    }

    #[tokio::test]
    async fn finish_run_persists_orphaned_records() {
        let store = store().await;
        let hub = Arc::new(InteractionHub::with_store(store.clone()));
        let run = hub.begin(1, 1);
        let mut future = run.request(request("perm-1"));
        poll_once(&mut future).await;

        let records = run.finish().await.unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].status, InteractionStatus::Orphaned);
        assert_eq!(future.await.unwrap(), InteractionDecision::Cancelled);
        let rows = store.list(1, &[InteractionStatus::Orphaned]).await.unwrap();
        assert_eq!(rows.len(), 1);
        // 重复收尾不产生新的状态迁移。
        assert!(run.finish().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn switching_to_full_auto_approves_pending_and_future_permissions() {
        let hub = Arc::new(InteractionHub::default());
        hub.sync_room_permission_mode(1, RoomPermissionMode::Auto);
        let run = hub.begin(1, 10);
        assert_eq!(
            run.current_permission_mode(),
            Some(RoomPermissionMode::Auto)
        );
        let pending = run.request(request("perm-pending"));
        hub.apply_room_permission_mode(1, RoomPermissionMode::Full)
            .await;
        assert_eq!(
            pending.await.unwrap(),
            InteractionDecision::selected("allow_always")
        );
        assert!(hub.list(1, 10).is_empty());
        assert_eq!(
            run.current_permission_mode(),
            Some(RoomPermissionMode::Full)
        );
        let next = run.request(request("perm-next")).await.unwrap();
        assert_eq!(next, InteractionDecision::selected("allow_always"));
        assert!(hub.list(1, 10).is_empty(), "完全访问下不再登记人工审批");
    }

    #[tokio::test]
    async fn switching_to_plan_auto_denies_pending_permissions() {
        let hub = Arc::new(InteractionHub::default());
        let run = hub.begin(1, 10);
        let pending = run.request(request("perm-pending"));
        hub.apply_room_permission_mode(1, RoomPermissionMode::Plan)
            .await;
        assert_eq!(
            pending.await.unwrap(),
            InteractionDecision::selected("deny")
        );
        assert!(hub.list(1, 10).is_empty());
    }

    #[tokio::test]
    async fn permission_mode_switch_leaves_questions_pending() {
        let hub = Arc::new(InteractionHub::default());
        let run = hub.begin(1, 10);
        let pending = run.request(question("question-1"));
        hub.apply_room_permission_mode(1, RoomPermissionMode::Full)
            .await;
        assert_eq!(hub.list(1, 10).len(), 1);
        assert_eq!(hub.list(1, 10)[0].id, "question-1");
        run.finish().await.unwrap();
        assert_eq!(pending.await.unwrap(), InteractionDecision::Cancelled);
    }

    #[tokio::test]
    async fn full_mode_switch_persists_auto_resolution() {
        let store = store().await;
        let hub = Arc::new(InteractionHub::with_store(store.clone()));
        hub.sync_room_permission_mode(1, RoomPermissionMode::Auto);
        let run = hub.begin(1, 1);
        let mut pending = run.request(request("perm-full"));
        poll_once(&mut pending).await;
        hub.apply_room_permission_mode(1, RoomPermissionMode::Full)
            .await;
        assert_eq!(
            pending.await.unwrap(),
            InteractionDecision::selected("allow_always")
        );
        let rows = store.list(1, &[InteractionStatus::Resolved]).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].request.id, "perm-full");
    }
}
