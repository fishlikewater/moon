//! Webhook 凭据管理与外部触发。
//!
//! 凭据是房间级能力令牌：只允许在所属房间创建并启动任务；列表与响应
//! 从不返回 token 或哈希。限速是进程内窗口，与远程配对同一先例。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::access::random_hex;
use crate::domain::webhook::{RoomWebhook, WebhookCreated, WebhookTriggerResult};
use crate::error::{AppError, AppResult};
use crate::services::parse_id_label;
use crate::services::remote_access::hash_token;
use crate::services::tasks::TaskService;
use crate::store::rooms::RoomStore;
use crate::store::tasks::TaskStore;
use crate::store::webhooks::{DeliveryClaim, WebhookStore};

/// 凭据随机字节数；十六进制后 64 位。
pub const WEBHOOK_TOKEN_BYTES: usize = 32;
/// 名称最大字符数。
pub const WEBHOOK_NAME_MAX_CHARS: usize = 100;
/// 同一凭据每分钟允许的触发尝试次数。
pub const TRIGGER_RATE_LIMIT: u32 = 30;
/// 限速窗口。
pub const TRIGGER_RATE_WINDOW: Duration = Duration::from_secs(60);

pub struct WebhookService {
    store: WebhookStore,
    rooms: RoomStore,
    tasks: std::sync::Arc<TaskService>,
    task_store: TaskStore,
    limiter: RateLimiter,
}

impl WebhookService {
    pub fn new(
        store: WebhookStore,
        rooms: RoomStore,
        tasks: std::sync::Arc<TaskService>,
        task_store: TaskStore,
    ) -> Self {
        Self {
            store,
            rooms,
            tasks,
            task_store,
            limiter: RateLimiter::new(TRIGGER_RATE_LIMIT, TRIGGER_RATE_WINDOW),
        }
    }

    /// 创建凭据；明文 token 只出现在返回值里。
    pub async fn create(&self, raw_room_id: &str, body: &Value) -> AppResult<WebhookCreated> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        if self.rooms.get_by_id(room_id).await?.is_none() {
            return Err(AppError::not_found(format!("房间不存在：{room_id}")));
        }
        let name = body
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if name.is_empty() {
            return Err(AppError::validation("name 必须是非空字符串"));
        }
        if name.chars().count() > WEBHOOK_NAME_MAX_CHARS {
            return Err(AppError::validation(format!(
                "name 不能超过 {WEBHOOK_NAME_MAX_CHARS} 字符"
            )));
        }
        let token = random_hex(WEBHOOK_TOKEN_BYTES)?;
        let webhook = self
            .store
            .create(room_id, name, &hash_token(&token))
            .await?;
        Ok(WebhookCreated { webhook, token })
    }

    pub async fn list(&self, raw_room_id: &str) -> AppResult<Vec<RoomWebhook>> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        if self.rooms.get_by_id(room_id).await?.is_none() {
            return Err(AppError::not_found(format!("房间不存在：{room_id}")));
        }
        self.store.list_by_room(room_id).await
    }

    pub async fn remove(&self, raw_id: &str) -> AppResult<()> {
        let id = parse_id_label(raw_id, "Webhook")?;
        if self.store.remove(id).await? {
            Ok(())
        } else {
            Err(AppError::not_found(format!("Webhook 不存在：{id}")))
        }
    }

    /// 外部触发：鉴权 → 限速 → 启动条件预检 → 投递占位 → 建任务并激活。
    pub async fn trigger(
        &self,
        token: &str,
        delivery: Option<&str>,
        payload: Value,
    ) -> AppResult<WebhookTriggerResult> {
        let token = token.trim();
        if token.is_empty() {
            return Err(AppError::unauthorized("缺少或无效的 webhook 令牌"));
        }
        let webhook = self
            .store
            .find_by_token_hash(&hash_token(token))
            .await?
            .ok_or_else(|| AppError::unauthorized("缺少或无效的 webhook 令牌"))?;
        if !self.limiter.check(webhook.id) {
            return Err(AppError::too_many_requests("触发过于频繁，请稍后重试"));
        }

        // 预检必须在创建任务前完成：条件不满足时返回 409 且不留下任务。
        let room = self
            .rooms
            .get_by_id(webhook.room_id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("房间不存在：{}", webhook.room_id)))?;
        let Some(moderator) = room.moderator_agent_id else {
            return Err(AppError::constraint("房间未设置主持人，无法启动编排"));
        };
        if !room.member_ids.contains(&moderator) {
            return Err(AppError::constraint(
                "房间主持人不是房间成员，无法启动编排",
            ));
        }

        let delivery_id = match delivery.map(str::trim) {
            Some("") => return Err(AppError::validation("X-Moon-Delivery 不能为空")),
            Some(value) => Some(value),
            None => None,
        };
        if let Some(delivery_id) = delivery_id {
            match self.store.claim_delivery(webhook.id, delivery_id).await? {
                DeliveryClaim::Claimed => {}
                DeliveryClaim::Duplicate(task_id) => {
                    let task = self.task_store.get_by_id(task_id).await?.ok_or_else(|| {
                        AppError::not_found(format!("投递关联的任务不存在：{task_id}"))
                    })?;
                    return Ok(WebhookTriggerResult {
                        task,
                        duplicate: true,
                    });
                }
                DeliveryClaim::InFlight => {
                    return Err(AppError::constraint("上一次投递仍在处理，请重试"));
                }
            }
        }

        let task = match self
            .tasks
            .create(&webhook.room_id.to_string(), payload)
            .await
        {
            Ok(task) => task,
            Err(error) => {
                self.release(webhook.id, delivery_id).await;
                return Err(error);
            }
        };
        let task = match self.tasks.activate(&task.id.to_string()).await {
            Ok((task, _started_now)) => task,
            Err(error) => {
                self.release(webhook.id, delivery_id).await;
                return Err(error);
            }
        };

        if let Some(delivery_id) = delivery_id {
            if let Err(error) = self
                .store
                .complete_delivery(webhook.id, delivery_id, task.id)
                .await
            {
                tracing::warn!(webhook_id = webhook.id, %error, "记录 webhook 投递失败");
            }
        }
        if let Err(error) = self.store.touch(webhook.id).await {
            tracing::warn!(webhook_id = webhook.id, %error, "更新 webhook 最近触发时间失败");
        }
        Ok(WebhookTriggerResult {
            task,
            duplicate: false,
        })
    }

    async fn release(&self, webhook_id: i64, delivery: Option<&str>) {
        let Some(delivery) = delivery else {
            return;
        };
        if let Err(error) = self.store.release_delivery(webhook_id, delivery).await {
            tracing::warn!(webhook_id, %error, "释放 webhook 投递占位失败");
        }
    }
}

/// 进程内固定窗口限速器；`check_at` 便于测试注入时间。
pub(crate) struct RateLimiter {
    limit: u32,
    window: Duration,
    state: Mutex<HashMap<i64, Window>>,
}

struct Window {
    started: Instant,
    count: u32,
}

impl RateLimiter {
    pub(crate) fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            state: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn check(&self, key: i64) -> bool {
        self.check_at(key, Instant::now())
    }

    fn check_at(&self, key: i64, now: Instant) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let window = state.entry(key).or_insert(Window {
            started: now,
            count: 0,
        });
        if now.duration_since(window.started) >= self.window {
            *window = Window {
                started: now,
                count: 0,
            };
        }
        if window.count >= self.limit {
            return false;
        }
        window.count += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limiter_blocks_after_limit() {
        let limiter = RateLimiter::new(2, Duration::from_secs(60));
        let start = Instant::now();
        assert!(limiter.check_at(7, start));
        assert!(limiter.check_at(7, start + Duration::from_secs(1)));
        assert!(!limiter.check_at(7, start + Duration::from_secs(2)));
        // 其他 webhook 不受影响；窗口过期后同一 webhook 重新计数。
        assert!(limiter.check_at(8, start + Duration::from_secs(2)));
        assert!(limiter.check_at(7, start + Duration::from_secs(61)));
    }
}
