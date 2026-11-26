//! 用量与模型单价路由：瘦转发层。

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::Value;

use crate::domain::usage::{ModelPrice, UsageSummary};
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::services::require_body;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/usage", get(summary))
        .route(
            "/api/usage/prices",
            get(list_prices).put(put_price).delete(delete_price),
        )
}

#[derive(Deserialize)]
struct SummaryQuery {
    from: Option<i64>,
    to: Option<i64>,
}

#[derive(Deserialize)]
struct PriceQuery {
    #[serde(rename = "modelId")]
    model_id: Option<String>,
}

async fn summary(
    State(state): State<AppState>,
    Query(query): Query<SummaryQuery>,
) -> AppResult<Json<UsageSummary>> {
    Ok(Json(
        state.usage_service.summary(query.from, query.to).await?,
    ))
}

async fn list_prices(State(state): State<AppState>) -> AppResult<Json<Vec<ModelPrice>>> {
    Ok(Json(state.usage_service.list_prices().await?))
}

async fn put_price(
    State(state): State<AppState>,
    body: Bytes,
) -> AppResult<Json<ModelPrice>> {
    let body = require_body(parse_json_body(&body)?)?;
    let model_id = body
        .get("modelId")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::validation("modelId 必须是字符串"))?;
    let price = body
        .get("pricePerMillionMicros")
        .and_then(Value::as_i64)
        .ok_or_else(|| AppError::validation("pricePerMillionMicros 必须是整数"))?;
    Ok(Json(state.usage_service.upsert_price(model_id, price).await?))
}

async fn delete_price(
    State(state): State<AppState>,
    Query(query): Query<PriceQuery>,
) -> AppResult<StatusCode> {
    let model_id = query
        .model_id
        .ok_or_else(|| AppError::validation("modelId 不能为空"))?;
    state.usage_service.delete_price(&model_id).await?;
    Ok(StatusCode::NO_CONTENT)
}
