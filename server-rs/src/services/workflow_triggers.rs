//! 工作流触发器：房间级凭据按固定版本启动运行。
//!
//! 与房间 webhook 同等级：token 明文只返回一次、库内 SHA-256、公开端点
//! 只认 token 头、投递幂等键与进程内限速。

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::access::random_hex;
use crate::domain::workflow::{
    WorkflowTrigger, WorkflowTriggerCreated, WorkflowTriggerResult,
};
use crate::error::{AppError, AppResult};
use crate::services::intake::{parse_delivery_id, RateLimiter};
use crate::services::parse_id_label;
use crate::services::remote_access::hash_token;
use crate::services::workflows::WorkflowService;
use crate::store::rooms::RoomStore;
use crate::store::workflow_triggers::{TriggerDeliveryClaim, WorkflowTriggerStore};

/// 凭据随机字节数；十六进制后 64 位。
pub const TRIGGER_TOKEN_BYTES: usize = 32;
/// 名称最大字符数。
pub const TRIGGER_NAME_MAX_CHARS: usize = 100;
/// 同一凭据每分钟允许的触发尝试次数。
pub const TRIGGER_RATE_LIMIT: u32 = 30;
/// 限速窗口。
pub const TRIGGER_RATE_WINDOW: Duration = Duration::from_secs(60);

pub struct WorkflowTriggerService {
    store: WorkflowTriggerStore,
    rooms: RoomStore,
    workflows: Arc<WorkflowService>,
    limiter: RateLimiter,
}

impl WorkflowTriggerService {
    pub fn new(
        store: WorkflowTriggerStore,
        rooms: RoomStore,
        workflows: Arc<WorkflowService>,
    ) -> Self {
        Self {
            store,
            rooms,
            workflows,
            limiter: RateLimiter::new(TRIGGER_RATE_LIMIT, TRIGGER_RATE_WINDOW),
        }
    }

    /// 创建凭据；未指定版本时固定当前最高版本。明文 token 只出现在返回值。
    pub async fn create(
        &self,
        raw_room_id: &str,
        body: &Value,
    ) -> AppResult<WorkflowTriggerCreated> {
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
        if name.chars().count() > TRIGGER_NAME_MAX_CHARS {
            return Err(AppError::validation(format!(
                "name 不能超过 {TRIGGER_NAME_MAX_CHARS} 字符"
            )));
        }
        let workflow_name = body
            .get("workflowName")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if workflow_name.is_empty() {
            return Err(AppError::validation("workflowName 必须是非空字符串"));
        }
        let version = match body.get("version") {
            None | Some(Value::Null) => None,
            Some(Value::Number(number)) => Some(
                number
                    .as_i64()
                    .ok_or_else(|| AppError::validation("version 必须是整数"))?,
            ),
            Some(_) => return Err(AppError::validation("version 必须是整数")),
        };
        let script = self
            .workflows
            .resolve_script(workflow_name, version)
            .await?;
        let token = random_hex(TRIGGER_TOKEN_BYTES)?;
        let body_map = crate::services::require_body(body.clone())?;
        let callback_url = crate::services::callbacks::parse_callback_url(&body_map)?;
        let callback_secret = match callback_url {
            Some(_) => Some(crate::services::callbacks::new_callback_secret()?),
            None => None,
        };
        let trigger = self
            .store
            .create(
                &script.name,
                script.version,
                room_id,
                name,
                &hash_token(&token),
                callback_url.as_deref(),
                callback_secret.as_deref(),
            )
            .await?;
        Ok(WorkflowTriggerCreated {
            trigger,
            token,
            callback_secret,
        })
    }

    pub async fn list(&self, raw_room_id: &str) -> AppResult<Vec<WorkflowTrigger>> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        if self.rooms.get_by_id(room_id).await?.is_none() {
            return Err(AppError::not_found(format!("房间不存在：{room_id}")));
        }
        self.store.list_by_room(room_id).await
    }

    pub async fn remove(&self, raw_id: &str) -> AppResult<()> {
        let id = parse_id_label(raw_id, "工作流触发器")?;
        if !self.store.remove(id).await? {
            return Err(AppError::not_found(format!("工作流触发器不存在：{id}")));
        }
        Ok(())
    }

    /// 公开触发：按创建时固定版本启动；同一 delivery 只启动一次。
    pub async fn trigger(
        &self,
        token: &str,
        delivery: Option<&str>,
        payload: Value,
    ) -> AppResult<WorkflowTriggerResult> {
        let token = token.trim();
        if token.is_empty() {
            return Err(AppError::unauthorized("缺少或无效的触发器令牌"));
        }
        let trigger = self
            .store
            .find_by_token_hash(&hash_token(token))
            .await?
            .ok_or_else(|| AppError::unauthorized("缺少或无效的触发器令牌"))?;
        if !self.limiter.check(trigger.id) {
            return Err(AppError::too_many_requests("触发过于频繁，请稍后重试"));
        }

        let delivery_id = parse_delivery_id(delivery)?;
        let Some(delivery_id) = delivery_id else {
            let run = self
                .workflows
                .start_version_from_trigger(
                    &trigger.workflow_name,
                    trigger.version,
                    &trigger.room_id.to_string(),
                    payload,
                    trigger.id,
                )
                .await?;
            self.store.touch(trigger.id).await?;
            return Ok(WorkflowTriggerResult {
                run,
                duplicate: false,
            });
        };

        match self.store.claim_delivery(trigger.id, delivery_id).await? {
            TriggerDeliveryClaim::Claimed => {}
            TriggerDeliveryClaim::Duplicate(run_id) => {
                let run = self
                    .workflows
                    .get_run(&run_id.to_string())
                    .await?
                    .run;
                return Ok(WorkflowTriggerResult {
                    run,
                    duplicate: true,
                });
            }
            TriggerDeliveryClaim::InFlight => {
                return Err(AppError::constraint("同一投递正在处理，请稍后重试"));
            }
        }

        match self
            .workflows
            .start_version_from_trigger(
                &trigger.workflow_name,
                trigger.version,
                &trigger.room_id.to_string(),
                payload,
                trigger.id,
            )
            .await
        {
            Ok(run) => {
                self.store
                    .complete_delivery(trigger.id, delivery_id, run.id)
                    .await?;
                self.store.touch(trigger.id).await?;
                Ok(WorkflowTriggerResult {
                    run,
                    duplicate: false,
                })
            }
            Err(error) => {
                self.store.release_delivery(trigger.id, delivery_id).await?;
                Err(error)
            }
        }
    }
}
