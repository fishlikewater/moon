//! 远程访问配对、权限分级与 WebSocket 升级的集成测试。
//!
//! 全部走真实路由装配与真实回环监听；令牌由测试注入，不绕过守卫。

use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use http_body_util::BodyExt;
use moon_server::access::AccessGuard;
use moon_server::db::Db;
use moon_server::static_web::{StaticAssets, WebAsset};
use moon_server::{build_app, AppState, AppStateOptions};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tower::ServiceExt;

const HOST_TOKEN: &str = "test-host-token";

struct GuardedApp {
    router: axum::Router,
    dir: tempfile::TempDir,
}

async fn guarded_app() -> GuardedApp {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    let mut state = AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions {
            adapter_factory: None,
            hub: None,
            access_guard: Some(AccessGuard::new(HOST_TOKEN)),
            remote_server: None,
        },
    )
    .await
    .unwrap();
    // 不依赖本地 web/dist：静态资源用固定小表验证分流。
    state.web_assets = Arc::new(StaticAssets::from_entries(vec![
        WebAsset {
            path: "index.html",
            bytes: b"<html><body>moon</body></html>",
            mime: "text/html; charset=utf-8",
        },
        WebAsset {
            path: "assets/app.js",
            bytes: b"console.log('moon')",
            mime: "text/javascript; charset=utf-8",
        },
    ]));
    GuardedApp {
        router: build_app(state),
        dir,
    }
}

async fn send(
    app: &GuardedApp,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let payload = match body {
        Some(value) => Body::from(serde_json::to_vec(&value).unwrap()),
        None => Body::empty(),
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .router
        .clone()
        .oneshot(builder.body(payload).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, body)
}

/// 以主令牌创建配对码并完成配对，返回设备令牌与 id。
async fn pair_device(app: &GuardedApp, scope: &str, name: &str) -> (String, i64) {
    let (status, body) = send(
        app,
        Method::POST,
        "/api/remote/pairing",
        Some(HOST_TOKEN),
        Some(json!({ "scope": scope })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "创建配对码失败：{body}");
    let code = body["code"].as_str().expect("code").to_string();

    let (status, body) = send(
        app,
        Method::POST,
        "/api/remote/pair",
        None,
        Some(json!({ "code": code, "name": name })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "配对失败：{body}");
    (
        body["token"].as_str().expect("token").to_string(),
        body["device"]["id"].as_i64().expect("device id"),
    )
}

/// 直接读取响应头与原始 body，用于验证静态资源。
async fn raw_get(
    app: &GuardedApp,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, String, Vec<u8>) {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .router
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, content_type, bytes.to_vec())
}

#[tokio::test]
async fn static_assets_are_public_and_spa_falls_back() {
    let app = guarded_app().await;

    let (status, content_type, body) = raw_get(&app, "/", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, "text/html; charset=utf-8");
    assert_eq!(body, b"<html><body>moon</body></html>");

    let (status, content_type, body) = raw_get(&app, "/assets/app.js", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, "text/javascript; charset=utf-8");
    assert_eq!(body, b"console.log('moon')");

    // 无扩展名的前端路由回落 index.html。
    let (status, content_type, _) = raw_get(&app, "/rooms/12", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, "text/html; charset=utf-8");

    // 缺失的静态文件与穿越路径都不会拿到 index.html。
    let (status, _, _) = raw_get(&app, "/assets/missing.js", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = raw_get(&app, "/../Cargo.toml", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn unknown_api_still_returns_json_404() {
    let app = guarded_app().await;

    let (status, body) = send(&app, Method::GET, "/api/nope", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "UNAUTHORIZED");

    let (status, body) = send(&app, Method::GET, "/api/nope", Some(HOST_TOKEN), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "NOT_FOUND");
}

#[tokio::test]
async fn pairing_requires_host_token() {
    let app = guarded_app().await;
    let (status, body) = send(
        &app,
        Method::POST,
        "/api/remote/pairing",
        None,
        Some(json!({ "scope": "read_only" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "UNAUTHORIZED");

    let (device_token, device_id) = pair_device(&app, "full", "平板").await;
    let (status, body) = send(
        &app,
        Method::POST,
        "/api/remote/pairing",
        Some(&device_token),
        Some(json!({ "scope": "read_only" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "FORBIDDEN");

    // 设备令牌不能列出或撤销设备，即使它自己是完全访问。
    let (status, body) = send(
        &app,
        Method::GET,
        "/api/remote/devices",
        Some(&device_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "FORBIDDEN");

    let (status, body) = send(
        &app,
        Method::DELETE,
        &format!("/api/remote/devices/{device_id}"),
        Some(&device_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "FORBIDDEN");
}

#[tokio::test]
async fn paired_device_can_call_api_and_get_ws_ticket() {
    let app = guarded_app().await;
    let (token, id) = pair_device(&app, "read_only", "手机").await;
    assert!(id > 0);

    let (status, _) = send(&app, Method::GET, "/api/agents", Some(&token), None).await;
    assert_eq!(status, StatusCode::OK);

    // 只读设备仍可申请 WebSocket 票据。
    let (status, body) = send(
        &app,
        Method::POST,
        "/api/ws-ticket",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["ticket"].as_str().is_some_and(|ticket| !ticket.is_empty()));
}

#[tokio::test]
async fn read_only_device_cannot_write() {
    let app = guarded_app().await;
    let workspace = app.dir.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();

    // 主令牌先建一个房间，供后续只读与可操作测试使用。
    let (status, room) = send(
        &app,
        Method::POST,
        "/api/rooms",
        Some(HOST_TOKEN),
        Some(json!({ "name": "房间", "workspaceDirs": [workspace.to_string_lossy()] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{room}");
    let room_id = room["id"].as_i64().unwrap();

    let (token, _) = pair_device(&app, "read_only", "只读设备").await;
    let (status, body) = send(&app, Method::GET, "/api/agents", Some(&token), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = send(
        &app,
        Method::POST,
        "/api/rooms",
        Some(&token),
        Some(json!({ "name": "只读不能建", "workspaceDirs": [workspace.to_string_lossy()] })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "FORBIDDEN");

    let (status, _) = send(
        &app,
        Method::PATCH,
        &format!("/api/rooms/{room_id}"),
        Some(&token),
        Some(json!({ "noMentionMode": "mentioned" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn operable_device_cannot_write_settings_or_enable_full() {
    let app = guarded_app().await;
    let workspace = app.dir.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();

    let (status, room) = send(
        &app,
        Method::POST,
        "/api/rooms",
        Some(HOST_TOKEN),
        Some(json!({ "name": "房间", "workspaceDirs": [workspace.to_string_lossy()] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{room}");
    let room_id = room["id"].as_i64().unwrap();

    let (token, _) = pair_device(&app, "operable", "可操作设备").await;

    // 改设置被拒。
    let (status, body) = send(
        &app,
        Method::PATCH,
        "/api/settings",
        Some(&token),
        Some(json!({ "runTimeoutSecs": 900 })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "FORBIDDEN");

    // 把房间切到 full 被拒。
    let (status, body) = send(
        &app,
        Method::PATCH,
        &format!("/api/rooms/{room_id}"),
        Some(&token),
        Some(json!({ "permissionMode": "full" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "FORBIDDEN");

    // 普通写操作仍允许：可操作设备能建房间。
    let (status, body) = send(
        &app,
        Method::POST,
        "/api/rooms",
        Some(&token),
        Some(json!({ "name": "可操作建房间", "workspaceDirs": [workspace.to_string_lossy()] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

#[tokio::test]
async fn revoked_device_is_rejected() {
    let app = guarded_app().await;
    let (token, id) = pair_device(&app, "full", "待撤销").await;

    let (status, devices) = send(
        &app,
        Method::GET,
        "/api/remote/devices",
        Some(HOST_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(devices.as_array().unwrap().len(), 1);

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/remote/devices/{id}"),
        Some(HOST_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, body) = send(&app, Method::GET, "/api/agents", Some(&token), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "UNAUTHORIZED");
}

/// 起真实回环服务，复用同一个 router（票据表与设备表共享）。
async fn start_server(app: &GuardedApp) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let router = app.router.clone();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (format!("127.0.0.1:{}", address.port()), handle)
}

async fn upgrade(
    base: &str,
    ticket: Option<&str>,
    token: Option<&str>,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    StatusCode,
> {
    let path = match ticket {
        Some(ticket) => format!("/ws?roomId=1&ticket={ticket}"),
        None => "/ws?roomId=1".to_string(),
    };
    let mut request = format!("ws://{base}{path}").into_client_request().unwrap();
    if let Some(token) = token {
        request.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
    }
    match tokio_tungstenite::connect_async(request).await {
        Ok((socket, response)) => {
            assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
            Ok(socket)
        }
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
            Err(response.status())
        }
        Err(error) => panic!("升级出现未预期错误：{error}"),
    }
}

#[tokio::test]
async fn websocket_accepts_device_token_and_ticket() {
    let app = guarded_app().await;
    let (base, handle) = start_server(&app).await;

    let (token, _) = pair_device(&app, "read_only", "实时设备").await;

    // 设备 Bearer 直接升级（101 由 helper 断言）。
    let mut socket = upgrade(&base, None, Some(&token))
        .await
        .expect("设备令牌应能升级");
    socket.close(None).await.ok();

    // 设备令牌换票据后用票据升级。
    let (status, body) = send(&app, Method::POST, "/api/ws-ticket", Some(&token), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ticket = body["ticket"].as_str().unwrap().to_string();
    let mut socket = upgrade(&base, Some(&ticket), None)
        .await
        .expect("票据应能升级");
    socket.close(None).await.ok();

    // 撤销后设备令牌不能升级。
    let (revoked_token, revoked_id) = pair_device(&app, "full", "将被撤销").await;
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/remote/devices/{revoked_id}"),
        Some(HOST_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let result = upgrade(&base, None, Some(&revoked_token)).await;
    assert_eq!(result.err(), Some(StatusCode::UNAUTHORIZED));

    handle.abort();
}
