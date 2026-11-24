//! 远程访问：一次性配对码、尝试限速与设备令牌签发/认证。
//!
//! 配对码只存在内存，服务重启即失效；设备令牌只在配对响应中出现一次，
//! 数据层仅保存 SHA-256 哈希。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::access::{constant_time_eq, random_hex};
use crate::domain::now_ms;
use crate::domain::remote::{RemoteDevice, RemoteScope};
use crate::error::{AppError, AppResult};
use crate::store::RemoteDeviceStore;

/// 配对码有效期。
pub const PAIRING_TTL: Duration = Duration::from_secs(300);
/// 单个配对码允许的错误尝试次数，达到后作废。
const MAX_ATTEMPTS: u32 = 5;
/// 配对尝试限速：每个窗口最多尝试次数（全局）。
const RATE_LIMIT: u32 = 10;
/// 限速窗口。
const RATE_WINDOW: Duration = Duration::from_secs(60);
/// 设备令牌随机字节数。
const TOKEN_BYTES: usize = 32;
/// 六位十进制的拒绝采样上限，消除取模偏差。
const CODE_SAMPLE_LIMIT: u32 = 4_290_000_000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingCode {
    pub code: String,
    /// epoch 毫秒，供本机界面展示倒计时。
    pub expires_at: i64,
}

#[derive(Debug, Clone)]
pub struct PairingOutcome {
    pub token: String,
    pub device: RemoteDevice,
}

#[derive(Debug)]
struct PairingEntry {
    code: String,
    scope: RemoteScope,
    expires_at: Instant,
    attempts: u32,
}

#[derive(Debug, Default)]
struct PairingState {
    entry: Option<PairingEntry>,
    window_start: Option<Instant>,
    window_count: u32,
}

#[derive(Clone)]
pub struct RemoteAccessService {
    store: RemoteDeviceStore,
    pairing_ttl: Duration,
    state: Arc<Mutex<PairingState>>,
}

impl RemoteAccessService {
    pub fn new(store: RemoteDeviceStore) -> Self {
        Self::with_ttl(store, PAIRING_TTL)
    }

    /// 测试注入短有效期。
    pub fn with_ttl(store: RemoteDeviceStore, pairing_ttl: Duration) -> Self {
        Self {
            store,
            pairing_ttl,
            state: Arc::new(Mutex::new(PairingState::default())),
        }
    }

    /// 创建配对码；新码覆盖旧码。
    pub fn create_pairing(&self, scope: RemoteScope) -> AppResult<PairingCode> {
        let code = generate_code()?;
        let now = Instant::now();
        let mut state = self.lock();
        state.entry = Some(PairingEntry {
            code: code.clone(),
            scope,
            expires_at: now + self.pairing_ttl,
            attempts: 0,
        });
        Ok(PairingCode {
            code,
            expires_at: now_ms() + self.pairing_ttl.as_millis() as i64,
        })
    }

    /// 用配对码换取设备令牌；成功即消费配对码。
    pub async fn pair(&self, code: &str, name: &str) -> AppResult<PairingOutcome> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::validation("设备名称不能为空"));
        }
        let scope = self.consume_code(code)?;
        let token = random_hex(TOKEN_BYTES)?;
        let device = self
            .store
            .create(name, scope, &hash_token(&token))
            .await?;
        Ok(PairingOutcome { token, device })
    }

    /// 校验设备令牌；命中后异步刷新最近访问时间。
    pub async fn authenticate(&self, token: &str) -> AppResult<Option<RemoteDevice>> {
        let device = self.store.find_active_by_hash(&hash_token(token)).await?;
        if let Some(device) = &device {
            if let Err(error) = self.store.touch_last_seen(device.id).await {
                tracing::warn!(device_id = device.id, %error, "更新设备最近访问时间失败");
            }
        }
        Ok(device)
    }

    pub async fn list_devices(&self) -> AppResult<Vec<RemoteDevice>> {
        self.store.list_active().await
    }

    /// 撤销设备；设备不存在或已撤销时返回 `None`。
    pub async fn revoke(&self, id: i64) -> AppResult<Option<RemoteDevice>> {
        let Some(device) = self.store.get_by_id(id).await? else {
            return Ok(None);
        };
        if self.store.revoke(id).await? {
            return Ok(Some(device));
        }
        Ok(None)
    }

    /// 校验并消费配对码；所有失败都返回同一句错误，不泄露原因。
    fn consume_code(&self, code: &str) -> AppResult<RemoteScope> {
        let now = Instant::now();
        let mut state = self.lock();

        if state
            .window_start
            .is_none_or(|start| now.duration_since(start) >= RATE_WINDOW)
        {
            state.window_start = Some(now);
            state.window_count = 0;
        }
        state.window_count += 1;
        if state.window_count > RATE_LIMIT {
            return Err(AppError::unauthorized("配对尝试过于频繁，请稍后再试"));
        }

        let Some(entry) = state.entry.as_mut() else {
            return Err(invalid_code());
        };
        if now >= entry.expires_at {
            state.entry = None;
            return Err(invalid_code());
        }
        if !constant_time_eq(code.trim().as_bytes(), entry.code.as_bytes()) {
            entry.attempts += 1;
            if entry.attempts >= MAX_ATTEMPTS {
                state.entry = None;
            }
            return Err(invalid_code());
        }

        let scope = entry.scope;
        state.entry = None;
        Ok(scope)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PairingState> {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

fn invalid_code() -> AppError {
    AppError::unauthorized("配对码无效或已过期")
}

/// 令牌哈希：十六进制 SHA-256，用于入库与比对。
pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn generate_code() -> AppResult<String> {
    loop {
        let mut buffer = [0u8; 4];
        getrandom::fill(&mut buffer).map_err(|error| {
            AppError::with_source(
                crate::error::ErrorCode::InternalError,
                "无法生成配对码",
                error,
            )
        })?;
        let value = u32::from_le_bytes(buffer);
        if value < CODE_SAMPLE_LIMIT {
            return Ok(format!("{:06}", value % 1_000_000));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    async fn service_with_ttl(ttl: Duration) -> RemoteAccessService {
        let db = Db::open_in_memory().await.expect("in-memory db");
        RemoteAccessService::with_ttl(RemoteDeviceStore::new(db), ttl)
    }

    async fn service() -> RemoteAccessService {
        service_with_ttl(PAIRING_TTL).await
    }

    #[tokio::test]
    async fn pairing_code_is_one_time() {
        let service = service().await;
        let pairing = service.create_pairing(RemoteScope::ReadOnly).expect("code");
        let first = service.pair(&pairing.code, "手机").await.expect("first");
        assert_eq!(first.device.scope, RemoteScope::ReadOnly);

        let second = service.pair(&pairing.code, "另一台").await;
        assert!(second.is_err());
    }

    #[tokio::test]
    async fn pairing_code_expires() {
        let service = service_with_ttl(Duration::from_millis(1)).await;
        let pairing = service.create_pairing(RemoteScope::Full).expect("code");
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(service.pair(&pairing.code, "手机").await.is_err());
    }

    #[tokio::test]
    async fn too_many_attempts_invalidates_code() {
        let service = service().await;
        let pairing = service.create_pairing(RemoteScope::Operable).expect("code");
        for _ in 0..MAX_ATTEMPTS {
            assert!(service.pair("000000x", "手机").await.is_err());
        }
        // 即使猜中正确码，达到错误上限后也不再可用。
        let correct = &pairing.code;
        assert!(service.pair(correct, "手机").await.is_err());
    }

    #[tokio::test]
    async fn pairing_rate_limit_blocks_attempts() {
        let service = service().await;
        // 先用错码消耗窗口额度；这期间是否有有效码不影响限速判定。
        for _ in 0..RATE_LIMIT {
            let _ = service.pair("999999", "手机").await;
        }
        // 新码在窗口内也不能绕过限速。
        let fresh = service.create_pairing(RemoteScope::Full).expect("code");
        assert!(service.pair(&fresh.code, "手机").await.is_err());
    }

    #[tokio::test]
    async fn token_is_stored_hashed() {
        let service = service().await;
        let pairing = service.create_pairing(RemoteScope::Full).expect("code");
        let outcome = service.pair(&pairing.code, "平板").await.expect("pair");

        // 明文令牌不能直接命中哈希列，哈希后才能命中。
        assert!(service
            .authenticate(&outcome.token)
            .await
            .expect("auth")
            .is_some());
        let stored = service
            .store
            .find_active_by_hash(&outcome.token)
            .await
            .expect("find");
        assert!(stored.is_none());
    }

    #[tokio::test]
    async fn revoke_hides_device_and_token() {
        let service = service().await;
        let pairing = service.create_pairing(RemoteScope::Full).expect("code");
        let outcome = service.pair(&pairing.code, "平板").await.expect("pair");

        let revoked = service.revoke(outcome.device.id).await.expect("revoke");
        assert!(revoked.is_some());
        assert!(service
            .authenticate(&outcome.token)
            .await
            .expect("auth")
            .is_none());
        assert!(service.revoke(outcome.device.id).await.expect("again").is_none());
    }
}
