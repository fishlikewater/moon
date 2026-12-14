//! 终态回调：任务与工作流进入终态时投递 HMAC-SHA256 签名事件。
//!
//! 投递失败按 5s 起翻倍退避，上限 300s，最多 6 次后落为 `failed`；
//! 回调失败不影响任务/工作流终态本身。签名密钥不入日志、不出响应。

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::access::random_hex;
use crate::domain::now_ms;
use crate::domain::task::{Task as TaskRecord, TaskStatus};
use crate::domain::workflow::{WorkflowRun, WorkflowRunStatus};
use crate::error::{AppError, AppResult};
use crate::services::parse_id;
use crate::store::callbacks::{CallbackDelivery, CallbackStore, CreateCallbackInput};
use crate::store::webhooks::WebhookStore;
use crate::store::workflow_triggers::WorkflowTriggerStore;

/// 签名密钥字节数；十六进制后 64 位。
pub const CALLBACK_SECRET_BYTES: usize = 32;
/// 回调地址最大长度。
pub const CALLBACK_URL_MAX_CHARS: usize = 2048;
/// 首次重试延迟。
pub const RETRY_BASE_SECS: i64 = 5;
/// 重试延迟上限。
pub const RETRY_MAX_SECS: i64 = 300;
/// 最多投递次数（含首次）。
pub const MAX_ATTEMPTS: i64 = 6;
/// 单次请求超时。
pub const CALLBACK_TIMEOUT: Duration = Duration::from_secs(10);
/// 列表最多返回条数。
pub const CALLBACK_LIST_LIMIT: i64 = 50;

/// 生成一次性回调签名密钥（创建响应返回）。
pub fn new_callback_secret() -> AppResult<String> {
    random_hex(CALLBACK_SECRET_BYTES)
}

/// 解析可选 `callbackUrl`：空串/缺失为 None；只接受 http/https。
pub fn parse_callback_url(body: &serde_json::Map<String, Value>) -> AppResult<Option<String>> {
    let Some(value) = body.get("callbackUrl") else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let text = value
        .as_str()
        .map(str::trim)
        .ok_or_else(|| AppError::validation("callbackUrl 必须是字符串"))?;
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > CALLBACK_URL_MAX_CHARS {
        return Err(AppError::validation(format!(
            "callbackUrl 不能超过 {CALLBACK_URL_MAX_CHARS} 字符"
        )));
    }
    if !(text.starts_with("http://") || text.starts_with("https://")) {
        return Err(AppError::validation("callbackUrl 必须是 http(s) 地址"));
    }
    Ok(Some(text.to_string()))
}

pub type CallbackFuture<'a> = Pin<Box<dyn Future<Output = Result<u16, String>> + Send + 'a>>;

/// 可注入的回调投递；返回 HTTP 状态码，传输错误返回字符串。
pub trait CallbackSender: Send + Sync {
    fn send<'a>(&'a self, url: &'a str, signature: &'a str, body: &'a [u8]) -> CallbackFuture<'a>;
}

pub struct ReqwestCallbackSender {
    http: reqwest::Client,
}

impl ReqwestCallbackSender {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(CALLBACK_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }
}

impl Default for ReqwestCallbackSender {
    fn default() -> Self {
        Self::new()
    }
}

impl CallbackSender for ReqwestCallbackSender {
    fn send<'a>(&'a self, url: &'a str, signature: &'a str, body: &'a [u8]) -> CallbackFuture<'a> {
        Box::pin(async move {
            let response = self
                .http
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header("X-Moon-Signature", signature)
                .body(body.to_vec())
                .send()
                .await
                .map_err(|error| format!("回调请求失败：{error}"))?;
            Ok(response.status().as_u16())
        })
    }
}

/// HMAC-SHA256，输出小写十六进制。
pub fn sign_hex(secret: &str, body: &[u8]) -> String {
    let mut block = [0_u8; 64];
    if secret.len() > block.len() {
        let digest = Sha256::digest(secret.as_bytes());
        block[..digest.len()].copy_from_slice(&digest);
    } else {
        block[..secret.len()].copy_from_slice(secret.as_bytes());
    }
    let mut inner = Sha256::new();
    let mut outer = Sha256::new();
    let mut inner_pad = [0x36_u8; 64];
    let mut outer_pad = [0x5c_u8; 64];
    for index in 0..64 {
        inner_pad[index] ^= block[index];
        outer_pad[index] ^= block[index];
    }
    inner.update(inner_pad);
    inner.update(body);
    let inner_digest = inner.finalize();
    outer.update(outer_pad);
    outer.update(inner_digest);
    outer
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub struct CallbackService {
    store: CallbackStore,
    webhooks: WebhookStore,
    triggers: WorkflowTriggerStore,
    sender: RwLock<Arc<dyn CallbackSender>>,
}

impl CallbackService {
    pub fn new(
        store: CallbackStore,
        webhooks: WebhookStore,
        triggers: WorkflowTriggerStore,
    ) -> Self {
        Self {
            store,
            webhooks,
            triggers,
            sender: RwLock::new(Arc::new(ReqwestCallbackSender::new())),
        }
    }

    pub fn set_sender(&self, sender: Arc<dyn CallbackSender>) {
        let mut current = self
            .sender
            .write()
            .unwrap_or_else(|error| error.into_inner());
        *current = sender;
    }

    fn sender(&self) -> Arc<dyn CallbackSender> {
        self.sender
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// webhook 来源任务进入 done/cancelled 时入队；其他任务返回 None。
    pub async fn enqueue_task(&self, task: &TaskRecord) -> AppResult<Option<i64>> {
        if task.source_kind.as_deref() != Some("webhook")
            || !matches!(task.status, TaskStatus::Done | TaskStatus::Cancelled)
        {
            return Ok(None);
        }
        let Some(hook_id) = task
            .source_ref
            .as_deref()
            .and_then(|raw| raw.parse::<i64>().ok())
        else {
            return Ok(None);
        };
        let Some(config) = self.webhooks.callback_config(hook_id).await? else {
            return Ok(None);
        };
        let payload = json!({
            "event": format!("task.{}", task.status.as_str()),
            "roomId": task.room_id,
            "target": {
                "kind": "task",
                "id": task.id,
                "status": task.status.as_str(),
                "title": task.title,
            },
            "at": now_ms(),
        });
        let delivery = self
            .store
            .enqueue(CreateCallbackInput {
                room_id: config.room_id,
                hook_kind: "webhook".to_string(),
                hook_id,
                target_kind: "task".to_string(),
                target_id: task.id,
                url: config.url,
                secret: config.secret,
                payload,
            })
            .await?;
        Ok(Some(delivery.id))
    }

    /// 触发器启动的工作流进入终态时入队；无触发器或未配置回调返回 None。
    pub async fn enqueue_workflow(&self, run: &WorkflowRun) -> AppResult<Option<i64>> {
        let Some(trigger_id) = run.trigger_id else {
            return Ok(None);
        };
        if !matches!(
            run.status,
            WorkflowRunStatus::Completed
                | WorkflowRunStatus::Stopped
                | WorkflowRunStatus::Failed
                | WorkflowRunStatus::Cancelled
        ) {
            return Ok(None);
        }
        let Some(config) = self.triggers.callback_config(trigger_id).await? else {
            return Ok(None);
        };
        let payload = json!({
            "event": format!("workflow.{}", run.status.as_str()),
            "roomId": run.room_id,
            "target": {
                "kind": "workflow_run",
                "id": run.id,
                "status": run.status.as_str(),
                "title": run.title.clone().unwrap_or_else(|| run.name.clone()),
            },
            "at": now_ms(),
        });
        let delivery = self
            .store
            .enqueue(CreateCallbackInput {
                room_id: config.room_id,
                hook_kind: "workflow_trigger".to_string(),
                hook_id: trigger_id,
                target_kind: "workflow_run".to_string(),
                target_id: run.id,
                url: config.url,
                secret: config.secret,
                payload,
            })
            .await?;
        Ok(Some(delivery.id))
    }

    /// 一轮投递：取到期批次并逐个发送；返回成功投递数。
    pub async fn tick(&self, now: i64) -> AppResult<usize> {
        let mut sent = 0_usize;
        for delivery in self.store.due(now).await? {
            if !self.store.claim(delivery.id, now).await? {
                continue;
            }
            match self.deliver(&delivery).await {
                Ok(()) => {
                    self.store
                        .mark_sent(delivery.id, delivery.attempts + 1)
                        .await?;
                    sent += 1;
                }
                Err(message) => {
                    self.record_failure(&delivery, &message).await?;
                }
            }
        }
        Ok(sent)
    }

    async fn deliver(&self, delivery: &CallbackDelivery) -> Result<(), String> {
        let body = serde_json::to_vec(&delivery.payload)
            .map_err(|error| format!("回调载荷序列化失败：{error}"))?;
        let signature = sign_hex(&delivery.secret, &body);
        let status = self
            .sender()
            .send(&delivery.url, &signature, &body)
            .await?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(format!("回调返回 HTTP {status}"))
        }
    }

    async fn record_failure(&self, delivery: &CallbackDelivery, message: &str) -> AppResult<()> {
        let attempts = delivery.attempts + 1;
        if attempts >= MAX_ATTEMPTS {
            self.store
                .mark_failed(delivery.id, attempts, message)
                .await?;
            tracing::warn!(
                delivery_id = delivery.id,
                attempts,
                "回调达到重试上限"
            );
            return Ok(());
        }
        let delay = RETRY_BASE_SECS
            .saturating_mul(1_i64 << (attempts - 1).min(10))
            .min(RETRY_MAX_SECS);
        self.store
            .schedule_retry(
                delivery.id,
                attempts,
                now_ms().saturating_add(delay * 1000),
                message,
            )
            .await?;
        Ok(())
    }

    pub async fn list_by_room(&self, raw_room_id: &str) -> AppResult<Vec<CallbackDelivery>> {
        let room_id = parse_id(raw_room_id)?;
        self.store.list_by_room(room_id, CALLBACK_LIST_LIMIT).await
    }
}

pub fn spawn_callback_loop(service: Arc<CallbackService>, period: Duration) {
    crate::services::task_scheduler::spawn_periodic(period, move || {
        let service = service.clone();
        async move {
            match service.tick(now_ms()).await {
                Ok(0) => {}
                Ok(sent) => tracing::info!(sent, "callback tick"),
                Err(error) => tracing::warn!(%error, "callback tick failed"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc4231_case_two() {
        let signature = sign_hex("Jefe", b"what do ya want for nothing?");
        assert_eq!(
            signature,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn callback_url_validation() {
        let mut body = serde_json::Map::new();
        assert_eq!(parse_callback_url(&body).unwrap(), None);
        body.insert("callbackUrl".into(), json!(""));
        assert_eq!(parse_callback_url(&body).unwrap(), None);
        body.insert("callbackUrl".into(), json!("http://127.0.0.1:9000/hook"));
        assert_eq!(
            parse_callback_url(&body).unwrap(),
            Some("http://127.0.0.1:9000/hook".to_string())
        );
        body.insert("callbackUrl".into(), json!("ftp://x"));
        assert!(parse_callback_url(&body).is_err());
        let too_long = format!("https://x/{}", "a".repeat(2048));
        body.insert("callbackUrl".into(), json!(too_long));
        assert!(parse_callback_url(&body).is_err());
    }

    #[test]
    fn retry_delay_doubles_until_cap() {
        let delay = |attempts: i64| RETRY_BASE_SECS
            .saturating_mul(1_i64 << (attempts - 1).min(10))
            .min(RETRY_MAX_SECS);
        assert_eq!(delay(1), 5);
        assert_eq!(delay(2), 10);
        assert_eq!(delay(5), 80);
        assert_eq!(delay(9), 300);
    }
}
