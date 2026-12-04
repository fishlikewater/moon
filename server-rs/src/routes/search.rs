//! 搜索路由：`GET /api/search` 的参数解析与薄转发。
//!
//! 查询语义（空查询、MATCH 构造、分组与 limit 截断）在 `SearchService`；
//! 路由只把 HTTP 参数转换为结构化参数并保留既有 400 错误码。

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};

use crate::domain::search::{SearchKind, SearchResponse};
use crate::error::{AppError, AppResult};
use crate::services::search::{SearchParams, DEFAULT_LIMIT};
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/search", get(search))
}

async fn search(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<SearchResponse>> {
    let q = query.get("q").cloned().unwrap_or_default();
    let kind = match query.get("kind") {
        Some(raw) => SearchKind::parse(raw)?,
        None => SearchKind::All,
    };
    let room_id = match query.get("roomId") {
        Some(raw) => {
            let id = raw
                .parse::<i64>()
                .map_err(|_| AppError::validation("roomId 必须是正整数"))?;
            if id <= 0 {
                return Err(AppError::validation("roomId 必须是正整数"));
            }
            Some(id)
        }
        None => None,
    };
    let limit = match query.get("limit") {
        Some(raw) => raw
            .parse::<i64>()
            .map_err(|_| AppError::validation("limit 必须是整数"))?,
        None => DEFAULT_LIMIT,
    };
    Ok(Json(
        state
            .search_service
            .query(SearchParams {
                q,
                kind,
                room_id,
                limit,
            })
            .await?,
    ))
}
