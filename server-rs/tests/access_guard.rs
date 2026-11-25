//! 访问守卫的 HTTP 与 WebSocket 集成测试。
//!
//! 全部走真实路由装配与真实回环监听，锁定状态码、错误码与握手结果，
//! 不用缩小断言或跳过路径来规避守卫。

mod common;

use std::time::Duration;

use axum::body::Body;
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use common::{setup, TestApp};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use moon_server::access::AccessGuard;
use moon_server::db::Db;
use moon_server::{build_app, AppState, AppStateOptions};
use serde_json::Value;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;

const TOKEN: &str = "test-access-token";
const ALLOWED_ORIGIN: &str = "http://tauri.localhost";

/// 装配带守卫的应用；令牌由测试注入，端口不参与。
async fn guarded_app(token: &str) -> TestApp {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    let state = AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions {
            adapter_factory: None,
            hub: None,
            access_guard: Some(AccessGuard::new(token)),
            remote_server: None,
        },
    )
    .await
    .unwrap();
    let router = build_app(state.clone());
    TestApp { router, state, dir }
}

/// 发请求并按 JSON 契约解析响应；`token` 为 `None` 时不带凭据。
async fn send(
    app: &TestApp,
    method: Method,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, Value) {
    send_router(&app.router, method, uri, token).await
}

async fn send_router(
    router: &axum::Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

/// 起真实回环服务；返回可复用的 router（同一个 state/tickets）与基地址。
async fn start_guarded_server(
    guard: AccessGuard,
) -> (
    String,
    axum::Router,
    tokio::task::JoinHandle<()>,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    let state = AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions {
            adapter_factory: None,
            hub: None,
            access_guard: Some(guard),
            remote_server: None,
        },
    )
    .await
    .unwrap();
    let router = build_app(state);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let served = router.clone();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    (format!("127.0.0.1:{}", address.port()), router, handle, dir)
}

/// 用给定请求头升级；返回失败时的状态码与错误码。
async fn upgrade_result(
    url: &str,
    ticket: Option<&str>,
    token: Option<&str>,
    origin: Option<&str>,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    (StatusCode, Value),
> {
    let path = match ticket {
        Some(ticket) => format!("{url}{}&ticket={ticket}", url_separator(url)),
        None => url.to_string(),
    };
    let mut request = format!("ws://{path}").into_client_request().unwrap();
    if let Some(token) = token {
        request.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
    }
    if let Some(origin) = origin {
        request
            .headers_mut()
            .insert(header::ORIGIN, HeaderValue::from_str(origin).unwrap());
    }
    match tokio_tungstenite::connect_async(request).await {
        Ok((socket, response)) => {
            assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
            Ok(socket)
        }
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
            let status = response.status();
            let body = response
                .into_body()
                .map(|bytes| serde_json::from_slice(&bytes).unwrap())
                .unwrap_or(Value::Null);
            Err((status, body))
        }
        Err(error) => panic!("升级出现未预期错误：{error}"),
    }
}

fn url_separator(url: &str) -> char {
    if url.contains('?') {
        '&'
    } else {
        '?'
    }
}

/// 读取一帧文本；用不同 epoch 的水位触发服务端立即下发重同步信号。
async fn first_text_frame(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        let incoming = tokio::time::timeout(Duration::from_millis(500), socket.next()).await;
        if let Some(Ok(Message::Text(text))) = incoming.ok().flatten() {
            return serde_json::from_str(text.as_str()).unwrap();
        }
    }
    panic!("未收到任何文本帧");
}

#[tokio::test]
async fn api_requires_bearer_token() {
    let app = guarded_app(TOKEN).await;

    let (status, body) = send(&app, Method::GET, "/api/agents", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "UNAUTHORIZED");

    let (status, body) = send(&app, Method::GET, "/api/agents", Some("wrong-token")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "UNAUTHORIZED");

    let (status, _) = send(&app, Method::GET, "/api/agents", Some(TOKEN)).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn unknown_path_is_rejected_before_not_found() {
    let app = guarded_app(TOKEN).await;

    let (status, body) = send(&app, Method::GET, "/api/nope", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "UNAUTHORIZED");

    let (status, body) = send(&app, Method::GET, "/api/nope", Some(TOKEN)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "NOT_FOUND");
}

#[tokio::test]
async fn health_is_public() {
    let app = guarded_app(TOKEN).await;

    let (status, body) = send(&app, Method::GET, "/api/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, serde_json::json!({ "ok": true }));
}

#[tokio::test]
async fn ws_ticket_requires_token() {
    let app = guarded_app(TOKEN).await;

    let (status, body) = send(&app, Method::POST, "/api/ws-ticket", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "UNAUTHORIZED");

    let (status, body) = send(&app, Method::POST, "/api/ws-ticket", Some(TOKEN)).await;
    assert_eq!(status, StatusCode::OK);
    let ticket = body["ticket"].as_str().expect("票据必须是非空字符串");
    assert!(!ticket.is_empty());
}

#[tokio::test]
async fn unguarded_app_keeps_legacy_behavior() {
    let app = setup().await;

    let (status, _) = send(&app, Method::GET, "/api/agents", None).await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = send(&app, Method::POST, "/api/ws-ticket", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn ws_rejects_upgrade_without_credentials() {
    let (base, _router, _handle, _dir) = start_guarded_server(AccessGuard::new(TOKEN)).await;
    let url = format!("{base}/ws?roomId=1");

    let (status, body) = upgrade_result(&url, None, None, None)
        .await
        .expect_err("无凭据必须拒绝升级");
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "UNAUTHORIZED");
}

#[tokio::test]
async fn ws_accepts_ticket_from_allowed_origin_once() {
    let (base, router, _handle, _dir) = start_guarded_server(AccessGuard::new(TOKEN)).await;
    let (status, body) = send_router(&router, Method::POST, "/api/ws-ticket", Some(TOKEN)).await;
    assert_eq!(status, StatusCode::OK);
    let ticket = body["ticket"].as_str().expect("票据必须存在").to_string();

    // 水位来自不同 epoch：服务端应立即下发重同步帧，证明连接真的升级成功。
    let url = format!("{base}/ws?roomId=1&afterEpoch=1&afterSeq=0");
    let mut socket = upgrade_result(&url, Some(&ticket), None, Some(ALLOWED_ORIGIN))
        .await
        .expect("合法票据与允许来源应升级成功");
    let frame = first_text_frame(&mut socket).await;
    assert_eq!(frame["type"], "resync_required");
    drop(socket);

    let (status, body) = upgrade_result(&url, Some(&ticket), None, Some(ALLOWED_ORIGIN))
        .await
        .expect_err("同一票据第二次必须被拒");
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "UNAUTHORIZED");
}

#[tokio::test]
async fn ws_rejects_disallowed_origin() {
    let (base, router, _handle, _dir) = start_guarded_server(AccessGuard::new(TOKEN)).await;
    let (_, body) = send_router(&router, Method::POST, "/api/ws-ticket", Some(TOKEN)).await;
    let ticket = body["ticket"].as_str().unwrap().to_string();

    let url = format!("{base}/ws?roomId=1");
    let (status, body) = upgrade_result(&url, Some(&ticket), None, Some("http://evil.example"))
        .await
        .expect_err("未知来源必须拒绝升级");
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "FORBIDDEN");
}

#[tokio::test]
async fn ws_accepts_bearer_without_origin() {
    let (base, _router, _handle, _dir) = start_guarded_server(AccessGuard::new(TOKEN)).await;
    let url = format!("{base}/ws?roomId=1");

    let mut socket = upgrade_result(&url, None, Some(TOKEN), None)
        .await
        .expect("无来源的 Bearer 客户端应升级成功");
    let _ = socket.close(None).await;
}

#[tokio::test]
async fn ws_rejects_expired_ticket() {
    let guard = AccessGuard::with_ticket_ttl(TOKEN, Duration::ZERO);
    let (base, router, _handle, _dir) = start_guarded_server(guard).await;
    let (status, body) = send_router(&router, Method::POST, "/api/ws-ticket", Some(TOKEN)).await;
    assert_eq!(status, StatusCode::OK);
    let ticket = body["ticket"].as_str().unwrap().to_string();

    let url = format!("{base}/ws?roomId=1");
    let (status, body) = upgrade_result(&url, Some(&ticket), None, Some(ALLOWED_ORIGIN))
        .await
        .expect_err("过期票据必须拒绝升级");
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "UNAUTHORIZED");
}
