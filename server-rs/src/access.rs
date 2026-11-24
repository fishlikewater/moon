//! 本机访问守卫：访问令牌、一次性 WebSocket 票据、来源白名单与端点文件。
//!
//! 凭据只存在于三处：后端内存、数据目录的 `endpoint.json`、页面运行时的
//! `window.__MOON_API_TOKEN__`。不写本地存储、不进日志、不放进 URL
//! （一次性票据除外）。

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::{header, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use axum::Json;
use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::AppState;

/// 允许的来源集合：Tauri 桌面窗口与本地 Vite 开发页面。
pub const ALLOWED_ORIGINS: [&str; 3] = [
    "http://tauri.localhost",
    "tauri://localhost",
    "http://localhost:5173",
];

/// WebSocket 一次性票据有效期。
pub const WS_TICKET_TTL: Duration = Duration::from_secs(60);

/// 数据目录下的端点文件名。
pub const ENDPOINT_FILE_NAME: &str = "endpoint.json";

/// 一次性 WebSocket 票据端点。
pub const WS_TICKET_PATH: &str = "/api/ws-ticket";

/// 访问令牌与票据的随机字节数。
const SECRET_BYTES: usize = 32;

/// 票据响应体：一次性短时凭据，只用于升级 WebSocket。
#[derive(Debug, Serialize)]
pub struct WsTicket {
    pub ticket: String,
}

/// 访问守卫：持有本机令牌并签发一次性 WebSocket 票据。
///
/// `AppState` 会被按请求克隆，因此票据表用 `Arc<Mutex<_>>` 共享：
/// 换票端与升级端必须看到同一份票据。
#[derive(Clone)]
pub struct AccessGuard {
    token: String,
    /// 票据 → 签发时刻；核销时先移除再判断，保证一次性。
    tickets: Arc<Mutex<HashMap<String, Instant>>>,
    ticket_ttl: Duration,
}

impl AccessGuard {
    pub fn new(token: impl Into<String>) -> Self {
        Self::with_ticket_ttl(token, WS_TICKET_TTL)
    }

    /// 测试注入票据有效期，便于锁定“立即过期”语义。
    pub fn with_ticket_ttl(token: impl Into<String>, ticket_ttl: Duration) -> Self {
        Self {
            token: token.into(),
            tickets: Arc::new(Mutex::new(HashMap::new())),
            ticket_ttl,
        }
    }

    /// 当前令牌，只应写进端点文件与页面初始化脚本。
    pub fn token(&self) -> &str {
        &self.token
    }

    /// 签发票据；顺带清理已过期项，避免表无限增长。
    pub fn issue_ticket(&self) -> AppResult<String> {
        let ticket = random_hex(SECRET_BYTES)?;
        let now = Instant::now();
        let ttl = self.ticket_ttl;
        let mut tickets = self.lock();
        tickets.retain(|_, issued| is_live(*issued, ttl, now));
        tickets.insert(ticket.clone(), now);
        Ok(ticket)
    }

    /// 校验 `Authorization: Bearer <token>` 请求头。
    pub fn check_bearer(&self, header: Option<&HeaderValue>) -> bool {
        let Some(header) = header else {
            return false;
        };
        let Ok(raw) = header.to_str() else {
            return false;
        };
        let Some((scheme, candidate)) = raw.split_once(' ') else {
            return false;
        };
        // RFC 7235：auth-scheme 大小写不敏感。
        if !scheme.eq_ignore_ascii_case("Bearer") {
            return false;
        }
        !candidate.is_empty() && constant_time_eq(candidate.as_bytes(), self.token.as_bytes())
    }

    /// 升级前校验：先凭据（票据核销或 Bearer），后来源。
    pub fn authorize_upgrade(
        &self,
        ticket: Option<&str>,
        auth: Option<&HeaderValue>,
        origin: Option<&HeaderValue>,
    ) -> AppResult<()> {
        let credentialed =
            ticket.is_some_and(|ticket| self.consume_ticket(ticket)) || self.check_bearer(auth);
        if !credentialed {
            return Err(AppError::unauthorized("缺少或无效的访问凭据"));
        }

        if let Some(origin) = origin {
            let allowed = origin
                .to_str()
                .is_ok_and(|origin| ALLOWED_ORIGINS.contains(&origin));
            if !allowed {
                return Err(AppError::forbidden("来源不在允许范围内"));
            }
        }
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Instant>> {
        self.tickets
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// 票据核销：先移除再判断有效期，确保同一票据只能用一次。
    fn consume_ticket(&self, ticket: &str) -> bool {
        let issued = self.lock().remove(ticket);
        issued.is_some_and(|issued| is_live(issued, self.ticket_ttl, Instant::now()))
    }
}

/// 读取端点文件：令牌有效则复用，否则生成；始终以当前端口写回。
pub fn load_or_create(path: &Path, port: u16) -> AppResult<AccessGuard> {
    let existing = std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|value| {
            value
                .get("token")
                .and_then(|token| token.as_str())
                .map(str::to_string)
        })
        .filter(|token| is_valid_token(token));

    let token = match existing {
        Some(token) => token,
        None => random_hex(SECRET_BYTES)?,
    };

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            AppError::with_source(
                crate::error::ErrorCode::InternalError,
                "无法创建端点文件所在目录",
                error,
            )
        })?;
    }
    let payload = serde_json::json!({ "port": port, "token": token });
    std::fs::write(path, payload.to_string()).map_err(|error| {
        AppError::with_source(
            crate::error::ErrorCode::InternalError,
            "无法写入端点文件",
            error,
        )
    })?;
    restrict_permissions(path)?;

    Ok(AccessGuard::new(token))
}

/// `/api` 守卫中间件：健康检查与 WebSocket 升级各自校验，其余路径一律要求 Bearer 令牌。
pub async fn guard_middleware(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Result<Response, AppError> {
    let path = request.uri().path();
    if path == "/api/health" || path == crate::ws::WS_PATH {
        return Ok(next.run(request).await);
    }
    match &state.access_guard {
        Some(guard) if guard.check_bearer(request.headers().get(header::AUTHORIZATION)) => {
            Ok(next.run(request).await)
        }
        _ => Err(AppError::unauthorized("缺少或无效的访问令牌")),
    }
}

/// 签发一次性 WebSocket 票据；只有守卫启用时该路由才存在。
pub async fn ws_ticket_handler(State(state): State<AppState>) -> AppResult<Json<WsTicket>> {
    let guard = state
        .access_guard
        .as_ref()
        .ok_or_else(|| AppError::unauthorized("访问守卫未启用"))?;
    Ok(Json(WsTicket {
        ticket: guard.issue_ticket()?,
    }))
}

/// 生成 `bytes` 字节的随机十六进制令牌；不引入 base64 依赖。
fn random_hex(bytes: usize) -> AppResult<String> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).map_err(|error| {
        AppError::with_source(
            crate::error::ErrorCode::InternalError,
            "无法生成随机访问凭据",
            error,
        )
    })?;
    let mut encoded = String::with_capacity(bytes * 2);
    for byte in buffer {
        use std::fmt::Write as _;
        let _ = write!(encoded, "{byte:02x}");
    }
    Ok(encoded)
}

/// 外部读入的令牌只有在与新生成的令牌同格式时才算有效。
///
/// 桌面端把令牌直接拼进页面初始化脚本的字符串字面量，含引号、空白或
/// 长度不符的值会破坏脚本或 `Bearer` 头，按损坏文件处理并重新生成。
fn is_valid_token(token: &str) -> bool {
    token.len() == SECRET_BYTES * 2
        && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// 票据是否仍在有效期内；`Instant + Duration` 越界视为过期。
fn is_live(issued: Instant, ttl: Duration, now: Instant) -> bool {
    issued
        .checked_add(ttl)
        .is_some_and(|expires_at| expires_at > now)
}

/// 常量时间比较，避免按字节提前返回泄露令牌前缀。
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (lhs, rhs) in left.iter().zip(right) {
        diff |= lhs ^ rhs;
    }
    diff == 0
}

/// 端点文件含令牌，Unix 下收紧为仅本人可读写。
#[cfg(unix)]
fn restrict_permissions(path: &Path) -> AppResult<()> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|error| {
        AppError::with_source(
            crate::error::ErrorCode::InternalError,
            "无法收紧端点文件权限",
            error,
        )
    })
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) -> AppResult<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;

    fn bearer(token: &str) -> HeaderValue {
        HeaderValue::from_str(&format!("Bearer {token}")).unwrap()
    }

    #[test]
    fn load_or_create_creates_then_reuses_token_and_updates_port() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(ENDPOINT_FILE_NAME);

        let first = load_or_create(&path, 3000).expect("首次创建端点文件");
        let raw = std::fs::read_to_string(&path).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["port"], 3000);
        assert_eq!(parsed["token"], first.token());
        assert_eq!(first.token().len(), SECRET_BYTES * 2);
        assert!(first.token().chars().all(|c| c.is_ascii_hexdigit()));

        let second = load_or_create(&path, 4100).expect("复用已有令牌");
        assert_eq!(second.token(), first.token());
        let raw = std::fs::read_to_string(&path).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["port"], 4100);
        assert_eq!(parsed["token"], first.token());
    }

    #[test]
    fn load_or_create_regenerates_on_missing_or_corrupt_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(ENDPOINT_FILE_NAME);

        std::fs::write(&path, "{\"port\":3000}").unwrap();
        let missing = load_or_create(&path, 3000).expect("缺少 token 时重新生成");
        assert_eq!(missing.token().len(), SECRET_BYTES * 2);

        std::fs::write(&path, "不是 JSON").unwrap();
        let corrupt = load_or_create(&path, 3000).expect("非法 JSON 时重新生成");
        assert_eq!(corrupt.token().len(), SECRET_BYTES * 2);

        std::fs::write(&path, "{\"port\":3000,\"token\":42}").unwrap();
        let numeric = load_or_create(&path, 3000).expect("token 非字符串时重新生成");
        assert_eq!(numeric.token().len(), SECRET_BYTES * 2);

        std::fs::write(&path, "{\"port\":3000,\"token\":\"  \"}").unwrap();
        let blank = load_or_create(&path, 3000).expect("空白 token 时重新生成");
        assert_eq!(blank.token().len(), SECRET_BYTES * 2);

        // 桌面端把令牌直接拼进页面初始化脚本：格式不合法的外部值必须重新生成。
        let injectable = serde_json::json!({ "port": 3000, "token": "abc\"; alert(1);//" });
        std::fs::write(&path, injectable.to_string()).unwrap();
        let escaped = load_or_create(&path, 3000).expect("含脚本字符的 token 必须重新生成");
        assert_eq!(escaped.token().len(), SECRET_BYTES * 2);
        assert!(escaped.token().chars().all(|c| c.is_ascii_hexdigit()));

        std::fs::write(&path, "{\"port\":3000,\"token\":\"abc123\"}").unwrap();
        let short = load_or_create(&path, 3000).expect("长度不符的 token 必须重新生成");
        assert_eq!(short.token().len(), SECRET_BYTES * 2);
        assert!(short.token().chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn ticket_is_single_use_and_expires() {
        let guard = AccessGuard::new("  secret-token  ".trim());
        let ticket = guard.issue_ticket().unwrap();
        assert_eq!(ticket.len(), SECRET_BYTES * 2);
        guard
            .authorize_upgrade(Some(&ticket), None, None)
            .expect("首次核销成功");
        let reused = guard
            .authorize_upgrade(Some(&ticket), None, None)
            .expect_err("同一票据第二次核销必须失败");
        assert_eq!(reused.code, ErrorCode::Unauthorized);

        let expiring = AccessGuard::with_ticket_ttl("secret-token", Duration::ZERO);
        let ticket = expiring.issue_ticket().unwrap();
        let expired = expiring
            .authorize_upgrade(Some(&ticket), None, None)
            .expect_err("零时长票据必须立即失效");
        assert_eq!(expired.code, ErrorCode::Unauthorized);
    }

    #[test]
    fn ticket_ttl_is_sixty_seconds() {
        // AC-003 的「60 秒有效」需要可失败的锁定：常量与生产构造路径都要钉住，
        // 只钉常量时把 `new` 改成别的时长仍会全绿。
        assert_eq!(WS_TICKET_TTL, Duration::from_secs(60));
        assert_eq!(AccessGuard::new("x").ticket_ttl, WS_TICKET_TTL);
    }

    #[test]
    fn authorize_upgrade_checks_credentials_then_origin() {
        let guard = AccessGuard::new("secret-token");
        let bad_origin = HeaderValue::from_static("http://evil.example");
        let valid = bearer("secret-token");
        let invalid = bearer("wrong-token");

        guard
            .authorize_upgrade(None, Some(&valid), None)
            .expect("无来源时 Bearer 放行");

        // 白名单里的每一项来源都必须能通过升级校验，不能只验证第一项。
        for origin in ALLOWED_ORIGINS {
            guard
                .authorize_upgrade(None, Some(&valid), Some(&HeaderValue::from_static(origin)))
                .expect("白名单来源放行");
        }

        // 循环只保证“表里的项都能过”，还要钉住表本身：否则把某一项替换成
        // 别的地址、长度不变时上面的循环不会失败。
        assert_eq!(
            ALLOWED_ORIGINS,
            [
                "http://tauri.localhost",
                "tauri://localhost",
                "http://localhost:5173"
            ]
        );

        // RFC 7235：auth-scheme 大小写不敏感。
        let lowercase = HeaderValue::from_static("bearer secret-token");
        guard
            .authorize_upgrade(None, Some(&lowercase), None)
            .expect("小写 scheme 同样放行");

        let forbidden = guard
            .authorize_upgrade(None, Some(&valid), Some(&bad_origin))
            .expect_err("未知来源必须被拒");
        assert_eq!(forbidden.code, ErrorCode::Forbidden);

        let unauthorized = guard
            .authorize_upgrade(
                None,
                Some(&invalid),
                Some(&HeaderValue::from_static(ALLOWED_ORIGINS[0])),
            )
            .expect_err("错误令牌必须被拒");
        assert_eq!(unauthorized.code, ErrorCode::Unauthorized);
    }
}
