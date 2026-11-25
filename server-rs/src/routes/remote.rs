//! 远程访问路由：配对码、配对与设备管理。
//!
//! `/api/remote/pair` 是唯一无需令牌的 API（由守卫放行），其余端点
//! 只允许本机主令牌调用。

use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, post};
use axum::{Json, Router};
use serde::Serialize;

use crate::access::RemotePrincipal;
use crate::domain::remote::{RemoteDevice, RemoteScope};
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::services::parse_id;
use crate::services::remote_access::PairingCode;
use crate::services::remote_server::RemoteServerStatus;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/remote/pairing", post(create_pairing))
        .route("/api/remote/pair", post(pair))
        .route("/api/remote/devices", axum::routing::get(list_devices))
        .route("/api/remote/devices/{id}", delete(revoke_device))
        .route("/api/remote/server", axum::routing::get(server_status))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PairResponse {
    token: String,
    device: RemoteDevice,
}

/// 创建配对码：只有本机主令牌可以决定新设备的权限级别。
async fn create_pairing(
    State(state): State<AppState>,
    principal: Option<Extension<RemotePrincipal>>,
    body: Bytes,
) -> AppResult<Json<PairingCode>> {
    require_host(principal.map(|extension| extension.0))?;
    let payload = parse_json_body(&body)?;
    let scope = payload
        .get("scope")
        .and_then(|value| value.as_str())
        .and_then(RemoteScope::parse)
        .ok_or_else(|| {
            AppError::validation("scope 必须是 read_only、operable 或 full 之一")
        })?;
    Ok(Json(state.remote_access.create_pairing(scope)?))
}

/// 用配对码换取设备令牌；守卫对这一条路径放行。
async fn pair(
    State(state): State<AppState>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<PairResponse>)> {
    let payload = parse_json_body(&body)?;
    let code = payload
        .get("code")
        .and_then(|value| value.as_str())
        .ok_or_else(|| AppError::validation("code 必须是字符串"))?;
    let name = payload
        .get("name")
        .and_then(|value| value.as_str())
        .ok_or_else(|| AppError::validation("name 必须是字符串"))?;
    let outcome = state.remote_access.pair(code, name).await?;
    Ok((
        StatusCode::CREATED,
        Json(PairResponse {
            token: outcome.token,
            device: outcome.device,
        }),
    ))
}

async fn list_devices(
    State(state): State<AppState>,
    principal: Option<Extension<RemotePrincipal>>,
) -> AppResult<Json<Vec<RemoteDevice>>> {
    require_host(principal.map(|extension| extension.0))?;
    Ok(Json(state.remote_access.list_devices().await?))
}

async fn revoke_device(
    State(state): State<AppState>,
    principal: Option<Extension<RemotePrincipal>>,
    Path(raw_id): Path<String>,
) -> AppResult<StatusCode> {
    require_host(principal.map(|extension| extension.0))?;
    let id = parse_id(&raw_id)?;
    match state.remote_access.revoke(id).await? {
        Some(_) => Ok(StatusCode::NO_CONTENT),
        None => Err(AppError::not_found(format!("远程设备不存在或已撤销：{id}"))),
    }
}

/// 远程监听状态：只有本机可以看到运行地址与证书指纹。
async fn server_status(
    State(state): State<AppState>,
    principal: Option<Extension<RemotePrincipal>>,
) -> AppResult<Json<RemoteServerStatus>> {
    require_host(principal.map(|extension| extension.0))?;
    Ok(Json(match &state.remote_server {
        Some(server) => server.status(),
        None => RemoteServerStatus {
            running: false,
            port: None,
            addresses: Vec::new(),
            fingerprint: None,
            not_after: None,
            error: None,
        },
    }))
}

/// 设备管理只允许本机主令牌；未注入守卫的测试装配保持可用。
fn require_host(principal: Option<RemotePrincipal>) -> AppResult<()> {
    match principal {
        None | Some(RemotePrincipal::Host) => Ok(()),
        Some(RemotePrincipal::Device(_)) => {
            Err(AppError::forbidden("只有本机可以管理远程设备"))
        }
    }
}
