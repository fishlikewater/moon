//! 运行查询路由：最近运行列表、单次运行详情与人工审批应答。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::event::RoomEvent;
use crate::domain::interaction::{
    InteractionDecision, InteractionKind, InteractionOption, InteractionRecord,
    InteractionRequest, InteractionStatus,
};
use crate::domain::now_ms;
use crate::domain::run::{
    AgentRun, RunActivity, RunChanges, RunDetailResponse, RunStatus,
};
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::services::chat::RunAgentOptions;
use crate::services::{parse_id, require_body, require_non_empty_string};
use crate::queue::QueueJobState;
use crate::store::RunStore;
use crate::AppState;

/// 审批重跑等待新运行落库的预算；超时后撤销仍在排队的任务。
const RETRY_START_TIMEOUT_MS: u64 = 10_000;
const RETRY_POLL_INTERVAL_MS: u64 = 20;

/// `moon ask` 等待时长边界（秒）。
const QUESTION_TIMEOUT_MIN_SECS: i64 = 60;
const QUESTION_TIMEOUT_MAX_SECS: i64 = 3600;
const QUESTION_TIMEOUT_DEFAULT_SECS: i64 = 300;
const QUESTION_MAX_OPTIONS: usize = 20;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/rooms/{id}/runs", get(list_runs))
        .route(
            "/api/rooms/{id}/run-activities",
            get(list_room_activities),
        )
        .route("/api/runs/active", get(list_active_runs))
        .route("/api/runs/{run_id}/report", post(submit_run_report))
        .route("/api/runs/{run_id}/questions", post(create_question))
        .route(
            "/api/runs/{run_id}/questions/{request_id}",
            get(get_question),
        )
        .route("/api/rooms/{id}/runs/{run_id}", get(get_run_detail))
        .route(
            "/api/rooms/{id}/runs/{run_id}/interactions",
            get(list_interactions).post(resolve_interaction),
        )
        .route(
            "/api/rooms/{id}/interactions",
            get(list_room_interactions),
        )
        .route(
            "/api/rooms/{id}/interactions/{interaction_id}/retry",
            axum::routing::post(retry_interaction),
        )
        .route(
            "/api/rooms/{id}/interactions/{interaction_id}/abandon",
            axum::routing::post(abandon_interaction),
        )
        .route(
            "/api/rooms/{id}/runs/{run_id}/cancel",
            axum::routing::post(cancel_run),
        )
        .route(
            "/api/rooms/{id}/runs/{run_id}/changes",
            get(get_run_changes),
        )
        .route(
            "/api/rooms/{id}/runs/{run_id}/outputs/download",
            get(download_run_output),
        )
        .route(
            "/api/rooms/{id}/runs/{run_id}/revert",
            axum::routing::post(revert_run),
        )
}

async fn list_runs(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<Vec<AgentRun>>> {
    Ok(Json(
        state
            .chat
            .list_runs(&id, query.get("limit").map(String::as_str))
            .await?,
    ))
}

/// 房间主线可见消息关联运行的历史活动；只读，按 runId、seq 升序。
async fn list_room_activities(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<RunActivity>>> {
    Ok(Json(state.chat.list_room_activities(&id).await?))
}

/// 所有运行中的运行；只读，按 id 升序。
async fn list_active_runs(State(state): State<AppState>) -> AppResult<Json<Vec<AgentRun>>> {
    Ok(Json(state.chat.list_active_runs().await?))
}

/// 执行器汇报当前状态；task 关联运行会联动任务状态。
async fn submit_run_report(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let report = state
        .run_report_service
        .report(&run_id, parse_json_body(&body)?)
        .await?;
    Ok(Json(json!(report)))
}

/// `moon ask` 创建的外部提问；写入持久化交互并由收件箱与房间卡片展示。
async fn create_question(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let run_id = parse_id(&run_id)?;
    let run = RunStore::new(state.db.clone())
        .get_by_id(run_id)
        .await?
        .ok_or_else(|| AppError::not_found(format!("运行不存在：{run_id}")))?;
    if run.status != RunStatus::Running {
        return Err(AppError::constraint("运行已结束，不能再提问"));
    }
    let body = require_body(parse_json_body(&body)?)?;
    let question = require_non_empty_string(body.get("question"), "question")?;
    let options = parse_question_options(body.get("options"))?;
    let timeout_secs = parse_question_timeout(body.get("timeoutSecs"))?;
    let request = InteractionRequest {
        id: next_question_id(),
        kind: InteractionKind::Question,
        title: question,
        detail: None,
        options,
        expires_at: now_ms() + timeout_secs * 1000,
    };
    state
        .interactions
        .create_question(run.room_id, run_id, request.clone())
        .await?;
    state.ws_hub.broadcast(
        run.room_id,
        &RoomEvent::InteractionRequested {
            room_id: run.room_id,
            run_id,
            request: request.clone(),
        },
    );
    Ok(Json(json!({
        "id": request.id,
        "runId": run_id,
        "status": InteractionStatus::Pending.as_str(),
        "expiresAt": request.expires_at,
        "options": request.options,
    })))
}

/// 读取提问状态与答案；pending 且过期时惰性标记 expired。
async fn get_question(
    State(state): State<AppState>,
    Path((run_id, request_id)): Path<(String, String)>,
) -> AppResult<Json<InteractionRecord>> {
    let run_id = parse_id(&run_id)?;
    let run = RunStore::new(state.db.clone())
        .get_by_id(run_id)
        .await?
        .ok_or_else(|| AppError::not_found(format!("运行不存在：{run_id}")))?;
    state
        .interactions
        .question(run.room_id, run_id, &request_id)
        .await?
        .map(Json)
        .ok_or_else(|| AppError::not_found(format!("提问不存在：{request_id}")))
}

fn parse_question_options(value: Option<&Value>) -> AppResult<Vec<InteractionOption>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| AppError::validation("options 必须是字符串数组"))?;
    if items.len() > QUESTION_MAX_OPTIONS {
        return Err(AppError::validation(format!(
            "options 最多 {QUESTION_MAX_OPTIONS} 个"
        )));
    }
    let mut options = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let label = item
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| AppError::validation("options 必须是非空字符串数组"))?;
        options.push(InteractionOption {
            id: format!("option-{}", index + 1),
            label: label.to_string(),
            description: None,
            kind: "option".to_string(),
        });
    }
    Ok(options)
}

fn parse_question_timeout(value: Option<&Value>) -> AppResult<i64> {
    let Some(value) = value else {
        return Ok(QUESTION_TIMEOUT_DEFAULT_SECS);
    };
    let secs = value
        .as_i64()
        .ok_or_else(|| AppError::validation("timeoutSecs 必须是整数秒"))?;
    Ok(secs.clamp(QUESTION_TIMEOUT_MIN_SECS, QUESTION_TIMEOUT_MAX_SECS))
}

fn next_question_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos() as u64)
        .unwrap_or(0);
    let value = nanos
        ^ COUNTER
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    format!("q-{value:016x}")
}

async fn get_run_detail(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> AppResult<Json<RunDetailResponse>> {
    Ok(Json(state.chat.get_run_detail(&id, &run_id).await?))
}

/// 该运行仍在等待的审批；运行结束或进程重启后返回空数组。
async fn list_interactions(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> AppResult<Json<Vec<InteractionRequest>>> {
    let room_id = parse_id(&id)?;
    let run_id = parse_id(&run_id)?;
    Ok(Json(state.interactions.list(room_id, run_id)))
}

/// 请求停止运行；非 running 幂等返回当前记录。
async fn cancel_run(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> AppResult<Json<AgentRun>> {
    Ok(Json(state.chat.cancel_run(&id, &run_id).await?))
}

/// 该运行的文件改动；无检查点时返回 `availability=unavailable`。
async fn get_run_changes(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> AppResult<Json<RunChanges>> {
    Ok(Json(state.chat.get_run_changes(&id, &run_id).await?))
}

#[derive(Debug, Deserialize)]
struct RunOutputQuery {
    path: Option<String>,
}

/// 读取本次运行新增/修改且仍存在的文件；仅用于预览与下载。
async fn download_run_output(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
    Query(query): Query<RunOutputQuery>,
) -> AppResult<Response> {
    let path = query.path.unwrap_or_default();
    if path.trim().is_empty() {
        return Err(AppError::validation("缺少 path 参数"));
    }
    let file = state.chat.read_run_output(&id, &run_id, &path).await?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!(
            "attachment; filename=\"{}\"",
            file.file_name
        ))
        .map_err(|_| AppError::internal("无法生成文件下载响应头"))?,
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok((headers, Bytes::from(file.bytes)).into_response())
}

/// 回退到运行前快照；运行进行中或没有检查点返回 409。
async fn revert_run(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> AppResult<Json<Value>> {
    let reverted = state.chat.revert_run(&id, &run_id).await?;
    Ok(Json(json!({ "reverted": reverted })))
}

async fn resolve_interaction(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let room_id = parse_id(&id)?;
    let run_id = parse_id(&run_id)?;
    let body = require_body(parse_json_body(&body)?)?;
    let interaction_id = require_non_empty_string(body.get("interactionId"), "interactionId")?;
    let action = require_non_empty_string(body.get("action"), "action")?;
    let decision = match action.as_str() {
        "select" => InteractionDecision::selected(require_non_empty_string(
            body.get("optionId"),
            "optionId",
        )?),
        "answer" => InteractionDecision::Answered {
            text: require_non_empty_string(body.get("text"), "text")?,
        },
        "decline" => InteractionDecision::Declined,
        "cancel" => InteractionDecision::Cancelled,
        other => {
            return Err(AppError::validation(format!(
                "未知的审批动作：{other}"
            )))
        }
    };
    state
        .interactions
        .resolve(room_id, run_id, &interaction_id, decision.clone())
        .await?;
    // 外部提问没有运行事件循环，服务端补发结果事件让卡片立即移除；
    // 适配器审批的同一事件由运行流再发一次，客户端按 id 幂等处理。
    state.ws_hub.broadcast(
        room_id,
        &RoomEvent::InteractionResolved {
            room_id,
            run_id,
            interaction_id: interaction_id.clone(),
            decision: decision.clone(),
        },
    );
    Ok(Json(json!({
        "resolved": true,
        "interactionId": interaction_id,
        "decision": decision,
    })))
}


/// 解析房间级状态过滤；缺省 `pending,orphaned`。
fn parse_status_filter(raw: Option<&String>) -> AppResult<Vec<InteractionStatus>> {
    let Some(raw) = raw else {
        return Ok(vec![
            InteractionStatus::Pending,
            InteractionStatus::Orphaned,
        ]);
    };
    let mut statuses = Vec::new();
    for item in raw.split(',').map(str::trim).filter(|item| !item.is_empty()) {
        let status = InteractionStatus::parse(item)
            .ok_or_else(|| AppError::validation(format!("未知交互状态：{item}")))?;
        if !statuses.contains(&status) {
            statuses.push(status);
        }
    }
    if statuses.is_empty() {
        return Err(AppError::validation("status 不能为空"));
    }
    Ok(statuses)
}

/// 房间级待处理交互：默认返回 pending + orphaned，供重连与无主卡片恢复。
async fn list_room_interactions(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<Vec<InteractionRecord>>> {
    let room_id = parse_id(&id)?;
    let statuses = parse_status_filter(query.get("status"))?;
    Ok(Json(
        state.interactions.list_room(room_id, &statuses).await?,
    ))
}

/// 用原运行的 prompt 以当前成员配置重新入队；原交互标为放弃。
///
/// 取消运行会暂停房间队列；只有重跑任务排到队首时才放行它，避免误放行
/// 其它排队任务。返回新创建的运行摘要，不阻塞到本次运行结束。
async fn retry_interaction(
    State(state): State<AppState>,
    Path((id, interaction_id)): Path<(String, String)>,
) -> AppResult<Json<AgentRun>> {
    let room_id = parse_id(&id)?;
    let interaction_id = parse_id(&interaction_id)?;
    let record = state
        .interactions
        .get(room_id, interaction_id)
        .await?
        .ok_or_else(|| AppError::not_found("交互不存在"))?;
    if !matches!(
        record.status,
        InteractionStatus::Orphaned | InteractionStatus::Expired | InteractionStatus::Cancelled
    ) {
        return Err(AppError::constraint("该审批当前不能重新运行"));
    }
    let run_store = RunStore::new(state.db.clone());
    let run = run_store
        .get_by_id(record.run_id)
        .await?
        .ok_or_else(|| AppError::not_found("原运行不存在"))?;
    if run.room_id != room_id {
        return Err(AppError::not_found("交互不存在"));
    }
    let members = state.room_store.list_members(room_id).await?;
    let agent = members
        .iter()
        .find(|agent| agent.id == run.agent_id)
        .cloned()
        .ok_or_else(|| AppError::constraint("原成员已不在房间"))?;

    // 预登记 ticket 后再交给受管入口：轮询与取消都按这一个任务定位，
    // 不会把同成员其它排队任务误判成重跑。
    let ticket = state.queue.reserve(room_id);
    let agent_id = agent.id;
    let previous_run_id = run.id;
    let prompt = run.prompt.clone();
    let replay_prompt = prompt.clone();
    let task_id = run.task_id;
    let chat = state.chat.clone();
    tokio::spawn(async move {
        if let Err(error) = chat
            .run_agent_queued(
                room_id,
                &agent,
                &replay_prompt,
                task_id,
                RunAgentOptions {
                    // 原 prompt 已包含房间历史与信封；重放时跳过重新组装，
                    // 但仍按当前成员配置注入 system prompt。
                    replay_prompt: true,
                    ..RunAgentOptions::default()
                },
                Some(ticket),
            )
            .await
        {
            tracing::warn!(error = %error.message, "重跑入队失败");
        }
    });

    // 取消运行会暂停队列：只有重跑任务排到队首时才放行它，避免误放行
    // 其它排队任务；非暂停状态任务会自行开跑。
    let mut stepped = false;
    let mut new_run_id = None;
    let mut waited_ms = 0_u64;
    while waited_ms < RETRY_START_TIMEOUT_MS {
        let snapshot = state.queue.snapshot(room_id);
        if !stepped && snapshot.paused {
            let is_head = snapshot.jobs.iter().any(|job| {
                job.id == ticket
                    && job.state == QueueJobState::Waiting
                    && job.position == 1
            });
            if is_head {
                state.queue.step(room_id).await?;
                stepped = true;
            }
        }
        if let Some(id) = run_store
            .find_id_by_prompt_after(room_id, agent_id, previous_run_id, &prompt)
            .await?
        {
            new_run_id = Some(id);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(RETRY_POLL_INTERVAL_MS)).await;
        waited_ms += RETRY_POLL_INTERVAL_MS;
    }

    let Some(new_run_id) = new_run_id else {
        // 超时后撤销仍在排队的任务，避免「已入队却报错」的重复副作用；
        // 已经开始运行的任务无法撤销。
        let _ = state.queue.cancel(room_id, ticket).await;
        return Err(AppError::constraint("重新运行未能启动，请稍后重试"));
    };
    let new_run = run_store
        .get_by_id(new_run_id)
        .await?
        .ok_or_else(|| AppError::internal("重新运行记录读取失败"))?;

    if !state.interactions.abandon(interaction_id).await? {
        // 并发重跑已抢先放弃该交互：撤销本次仍在排队的重复任务。
        let _ = state.queue.cancel(room_id, ticket).await;
        return Err(AppError::constraint("该审批状态已变化，请刷新后重试"));
    }
    Ok(Json(new_run))
}

/// 放弃无主/过期/取消的交互；pending 与已放弃返回 409。
async fn abandon_interaction(
    State(state): State<AppState>,
    Path((id, interaction_id)): Path<(String, String)>,
) -> AppResult<Json<Value>> {
    let room_id = parse_id(&id)?;
    let interaction_id = parse_id(&interaction_id)?;
    let record = state
        .interactions
        .get(room_id, interaction_id)
        .await?
        .ok_or_else(|| AppError::not_found("交互不存在"))?;
    if !matches!(
        record.status,
        InteractionStatus::Orphaned | InteractionStatus::Expired | InteractionStatus::Cancelled
    ) {
        return Err(AppError::constraint("该审批当前不能放弃"));
    }
    if !state.interactions.abandon(interaction_id).await? {
        return Err(AppError::constraint("该审批状态已变化，请刷新后重试"));
    }
    Ok(Json(
        json!({ "abandoned": true, "interactionId": interaction_id }),
    ))
}
