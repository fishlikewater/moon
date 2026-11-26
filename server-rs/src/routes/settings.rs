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
    let patch = parse_json_body(&body)?;
    let (current, next) = state.settings_service.prepare_update(&patch).await?;
    // 只在建议配置真的变化且最终为开启时校验：设置页每次提交整个设置对象，
    // 供应商被删除后不能让无关设置的保存失败，用户可随时关闭开关或改选。
    if suggestion_config_changed(&current, &next) && next.suggest_next_prompt_enabled {
        validate_suggestion_model(&state, &next).await?;
    }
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

/// 建议配置是否发生有效变化；只有变化才需要校验，重复提交旧值不阻塞保存。
fn suggestion_config_changed(current: &AppSettings, next: &AppSettings) -> bool {
    current.suggest_next_prompt_enabled != next.suggest_next_prompt_enabled
        || current.suggest_next_prompt_provider_id != next.suggest_next_prompt_provider_id
        || current.suggest_next_prompt_model_id != next.suggest_next_prompt_model_id
}

/// 开启建议功能时校验供应商存在、启用且模型在其模型列表中。
async fn validate_suggestion_model(state: &AppState, settings: &AppSettings) -> AppResult<()> {
    if settings.suggest_next_prompt_provider_id <= 0 {
        return Err(AppError::validation("开启建议下一提示前必须选择供应商"));
    }
    if settings.suggest_next_prompt_model_id.trim().is_empty() {
        return Err(AppError::validation("开启建议下一提示前必须选择模型"));
    }
    let provider = state
        .api_provider_service
        .get(settings.suggest_next_prompt_provider_id)
        .await
        .map_err(|_| AppError::validation("建议下一提示选择的供应商不存在"))?;
    if !provider.enabled {
        return Err(AppError::validation("建议下一提示选择的供应商已停用"));
    }
    if !provider
        .models
        .iter()
        .any(|model| model.id == settings.suggest_next_prompt_model_id)
    {
        return Err(AppError::validation(
            "建议下一提示选择的模型不在该供应商的模型列表中",
        ));
    }
    Ok(())
}
