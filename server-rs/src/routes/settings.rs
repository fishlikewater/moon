//! 应用设置路由。

use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::routing::get;
use axum::{Json, Router};

use crate::access::RemotePrincipal;
use crate::domain::settings::{AppSettings, AppSettingsResponse};
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/settings", get(get_settings).patch(update_settings))
}

async fn get_settings(State(state): State<AppState>) -> AppResult<Json<AppSettingsResponse>> {
    Ok(Json(state.settings_service.get().await?))
}

async fn update_settings(
    State(state): State<AppState>,
    principal: Option<Extension<RemotePrincipal>>,
    body: Bytes,
) -> AppResult<Json<AppSettings>> {
    // 只读设备已由守卫拦截写操作；可操作设备仍不得修改全局设置。
    if let Some(Extension(principal)) = principal {
        if !principal.is_full() {
            return Err(AppError::forbidden("当前设备权限不允许修改设置"));
        }
    }
    let (current, next) = state
        .settings_service
        .prepare_update(&parse_json_body(&body)?)
        .await?;
    // 先应用远程监听再落库：启动失败时不改变已保存配置，旧监听保持可用。
    if let Some(server) = &state.remote_server {
        let port = u16::try_from(next.remote_access_port).unwrap_or(8443);
        server
            .apply(
                next.remote_access_enabled,
                port,
                crate::build_remote_app(state.clone()),
            )
            .await?;
    }
    if let Err(error) = state.settings_service.save(&next).await {
        // 落库失败：把监听切回旧配置，避免内存状态与持久化不一致。
        if let Some(server) = &state.remote_server {
            let port = u16::try_from(current.remote_access_port).unwrap_or(8443);
            if let Err(rollback) = server
                .apply(
                    current.remote_access_enabled,
                    port,
                    crate::build_remote_app(state.clone()),
                )
                .await
            {
                tracing::warn!(%rollback, "回滚远程监听失败");
            }
        }
        return Err(error);
    }
    Ok(Json(next))
}
