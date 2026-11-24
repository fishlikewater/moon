//! 运行级人工交互登记：适配器等待决策，HTTP 接口提交决策。
//!
//! 待审批只保存在内存：运行结束、进程重启或超时都会让等待方按取消返回，
//! 不写入数据库，也不参与重启恢复。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::oneshot;

use crate::domain::interaction::{
    InteractionBroker, InteractionDecision, InteractionFuture, InteractionRequest,
};
use crate::error::{AppError, AppResult};

/// 单个进程内的交互登记表；由 `AppState` 持有，`ChatService` 按运行取句柄。
#[derive(Default)]
pub struct InteractionHub {
    pending: Mutex<HashMap<u64, PendingEntry>>,
    /// 内部登记键；请求自身的 id 只用于对外展示与匹配，可能跨运行重复。
    next_token: AtomicU64,
}

struct PendingEntry {
    room_id: i64,
    run_id: i64,
    request: InteractionRequest,
    responder: oneshot::Sender<InteractionDecision>,
}

impl InteractionHub {
    /// 为一次运行创建交互句柄；适配器通过它请求人工决策。
    pub fn begin(self: &Arc<Self>, room_id: i64, run_id: i64) -> RunInteractions {
        RunInteractions {
            hub: Arc::clone(self),
            room_id,
            run_id,
        }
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
                responder,
            },
        );
        Box::pin(async move {
            let wait = (request.expires_at - now_ms()).max(0) as u64;
            let decision = match tokio::time::timeout(Duration::from_millis(wait), receiver).await {
                Ok(Ok(decision)) => decision,
                Ok(Err(_)) | Err(_) => InteractionDecision::Cancelled,
            };
            self.lock().remove(&token);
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
    pub fn resolve(
        &self,
        room_id: i64,
        run_id: i64,
        interaction_id: &str,
        decision: InteractionDecision,
    ) -> AppResult<()> {
        let mut pending = self.lock();
        let token = pending
            .iter()
            .find(|(_, entry)| {
                entry.room_id == room_id
                    && entry.run_id == run_id
                    && entry.request.id == interaction_id
            })
            .map(|(token, _)| *token)
            .ok_or_else(|| AppError::constraint("该审批已处理或不存在"))?;
        if let InteractionDecision::Selected { option_id } = &decision {
            let options = &pending[&token].request.options;
            if !options.iter().any(|option| &option.id == option_id) {
                return Err(AppError::validation(format!("未知的审批选项：{option_id}")));
            }
        }
        let entry = pending
            .remove(&token)
            .expect("刚找到的登记项必须仍然存在");
        let _ = entry.responder.send(decision);
        Ok(())
    }

    /// 运行收尾：移除该运行的全部待审批，让等待方按取消返回。
    pub fn finish_run(&self, room_id: i64, run_id: i64) {
        let mut pending = self.lock();
        let tokens: Vec<u64> = pending
            .iter()
            .filter(|(_, entry)| entry.room_id == room_id && entry.run_id == run_id)
            .map(|(token, _)| *token)
            .collect();
        for token in tokens {
            if let Some(entry) = pending.remove(&token) {
                let _ = entry.responder.send(InteractionDecision::Cancelled);
            }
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
}

impl RunInteractions {
    /// 运行结束清理；重复调用安全。
    pub fn finish(&self) {
        self.hub.finish_run(self.room_id, self.run_id);
    }
}

impl InteractionBroker for RunInteractions {
    fn request(&self, request: InteractionRequest) -> InteractionFuture<'_> {
        self.hub.register(self.room_id, self.run_id, request)
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[cfg(test)]
mod tests {
    use super::*;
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
                    id: "deny".to_string(),
                    label: "拒绝".to_string(),
                    description: None,
                    kind: "deny".to_string(),
                },
            ],
            expires_at: default_expires_at(),
        }
    }

    #[tokio::test]
    async fn resolves_pending_request() {
        let hub = Arc::new(InteractionHub::default());
        let run = hub.begin(1, 10);
        let future = run.request(request("perm-1"));
        assert_eq!(hub.list(1, 10).len(), 1);
        hub.resolve(1, 10, "perm-1", InteractionDecision::selected("allow_once"))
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
            .unwrap();
        let _ = future.await.unwrap();
        let error = hub
            .resolve(1, 10, "perm-1", InteractionDecision::Cancelled)
            .expect_err("重复应答必须失败");
        assert_eq!(error.code, crate::error::ErrorCode::ConstraintViolation);
        let unknown = hub
            .resolve(1, 10, "missing", InteractionDecision::Cancelled)
            .expect_err("未知交互必须失败");
        assert_eq!(unknown.code, crate::error::ErrorCode::ConstraintViolation);
        let bad_option = hub
            .resolve(1, 10, "missing", InteractionDecision::selected("bogus"))
            .expect_err("未知选项必须失败");
        assert_eq!(bad_option.code, crate::error::ErrorCode::ConstraintViolation);
    }

    #[tokio::test]
    async fn unknown_option_is_rejected_by_existing_request() {
        let hub = Arc::new(InteractionHub::default());
        let run = hub.begin(1, 10);
        let future = run.request(request("perm-1"));
        let error = hub
            .resolve(1, 10, "perm-1", InteractionDecision::selected("bogus"))
            .expect_err("未知选项必须失败");
        assert_eq!(error.code, crate::error::ErrorCode::ValidationFailed);
        hub.resolve(1, 10, "perm-1", InteractionDecision::Cancelled)
            .unwrap();
        assert_eq!(future.await.unwrap(), InteractionDecision::Cancelled);
    }

    #[tokio::test]
    async fn finish_run_cancels_pending() {
        let hub = Arc::new(InteractionHub::default());
        let run = hub.begin(1, 10);
        let future = run.request(request("perm-1"));
        run.finish();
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
            .unwrap();
        assert_eq!(first_future.await.unwrap(), InteractionDecision::selected("deny"));
        assert_eq!(hub.list(1, 11).len(), 1, "另一个运行的待审批不受影响");
        hub.resolve(1, 11, "perm-1", InteractionDecision::Cancelled)
            .unwrap();
        assert_eq!(second_future.await.unwrap(), InteractionDecision::Cancelled);
    }
}
