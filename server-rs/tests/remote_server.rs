//! 远程 TLS 入口集成测试：证书、启停、入口授权与 Origin。
//!
//! 远程入口绑定 `0.0.0.0` 并强制 TLS；这里用回环地址与自签名证书
//! 做真实 HTTPS 请求，证明入口权限与启停回滚行为。

use std::net::TcpListener;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use moon_server::access::AccessGuard;
use moon_server::db::Db;
use moon_server::domain::remote::RemoteScope;
use moon_server::error::ErrorCode;
use moon_server::services::remote_server::RemoteServer;
use moon_server::{apply_remote_access, build_app, build_remote_app, AppState, AppStateOptions};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Error as WsError;
use tower::ServiceExt;

const HOST_TOKEN: &str = "test-host-token";

struct TestApp {
    state: AppState,
    _dir: TempDir,
}

async fn setup() -> TestApp {
    let dir = TempDir::new().expect("tempdir");
    let db = Db::open(dir.path().join("moon.db")).await.expect("db");
    let remote_server = Arc::new(RemoteServer::new(dir.path().join("tls")));
    let state = AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions {
            adapter_factory: None,
            hub: None,
            access_guard: Some(AccessGuard::new(HOST_TOKEN)),
            remote_server: Some(remote_server),
        },
    )
    .await
    .expect("state");
    TestApp { state, _dir: dir }
}

/// 找一个当前空闲的端口；测试内立即使用，冲突窗口可忽略。
fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
    listener.local_addr().expect("addr").port()
}

async fn local_request(app: &TestApp, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {HOST_TOKEN}"));
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    let request = builder
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .expect("request");
    let response = build_app(app.state.clone())
        .oneshot(request)
        .await
        .expect("response");
    let status = response.status();
    let bytes = http_body_util::BodyExt::collect(response.into_body())
        .await
        .expect("body")
        .to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn enable_remote(app: &TestApp, port: u16) -> (StatusCode, Value) {
    local_request(
        app,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "remoteAccessEnabled": true, "remoteAccessPort": port })),
    )
    .await
}

async fn remote_status(app: &TestApp) -> Value {
    let (status, body) = local_request(app, Method::GET, "/api/remote/server", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn https_client() -> reqwest::Client {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()
        .expect("client")
}

async fn wait_ready(client: &reqwest::Client, base: &str) {
    for _ in 0..60 {
        if client
            .get(format!("{base}/api/health"))
            .send()
            .await
            .is_ok_and(|response| response.status().is_success())
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("远程监听未在预期时间内就绪：{base}");
}

#[tokio::test]
async fn https_entry_serves_health_and_rejects_host_token() {
    let app = setup().await;
    let port = free_port();
    let (status, body) = enable_remote(&app, port).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let status = remote_status(&app).await;
    assert_eq!(status["running"], true);
    assert_eq!(status["port"].as_u64(), Some(port as u64));
    assert!(status["fingerprint"].as_str().is_some_and(|value| !value.is_empty()));
    let addresses = status["addresses"].as_array().expect("addresses");
    let loopback = format!("https://127.0.0.1:{port}");
    assert!(
        addresses
            .iter()
            .any(|value| value.as_str() == Some(loopback.as_str())),
        "监听地址应包含回环地址：{status}"
    );
    assert!(status["notAfter"].as_str().is_some_and(|value| !value.is_empty()));

    let client = https_client();
    let base = format!("https://127.0.0.1:{port}");
    wait_ready(&client, &base).await;

    let health = client.get(format!("{base}/api/health")).send().await.expect("health");
    assert_eq!(health.status(), StatusCode::OK);

    let agents = client
        .get(format!("{base}/api/agents"))
        .header(header::AUTHORIZATION, format!("Bearer {HOST_TOKEN}"))
        .send()
        .await
        .expect("agents");
    assert_eq!(agents.status(), StatusCode::FORBIDDEN);
    let body: Value = serde_json::from_str(&agents.text().await.expect("text")).expect("json");
    assert_eq!(body["error"]["code"], "FORBIDDEN");
}

#[tokio::test]
async fn device_token_can_call_api_and_request_ticket_on_remote_entry() {
    let app = setup().await;
    let port = free_port();
    let (status, body) = enable_remote(&app, port).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // 主令牌在本机创建配对码；远程入口只接受设备令牌。
    let (status, pairing) = local_request(
        &app,
        Method::POST,
        "/api/remote/pairing",
        Some(json!({ "scope": RemoteScope::ReadOnly.as_str() })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pairing}");

    let client = https_client();
    let base = format!("https://127.0.0.1:{port}");
    wait_ready(&client, &base).await;

    let paired = client
        .post(format!("{base}/api/remote/pair"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(
            serde_json::to_string(&json!({ "code": pairing["code"], "name": "远程走查设备" }))
                .expect("body"),
        )
        .send()
        .await
        .expect("pair");
    assert_eq!(paired.status(), StatusCode::CREATED);
    let paired: Value = serde_json::from_str(&paired.text().await.expect("text")).expect("json");
    let token = paired["token"].as_str().expect("token");

    let agents = client
        .get(format!("{base}/api/agents"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .send()
        .await
        .expect("agents");
    assert_eq!(agents.status(), StatusCode::OK);

    // 只读设备不允许调用工作流启动这类写端点，守卫在进入业务前拒绝。
    let workflow_start = client
        .post(format!("{base}/api/workflows/demo/runs"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(r#"{"roomId":1}"#)
        .send()
        .await
        .expect("workflow start");
    assert_eq!(workflow_start.status(), StatusCode::FORBIDDEN);

    // Host-only 状态接口不接受设备令牌。
    let server_status = client
        .get(format!("{base}/api/remote/server"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .send()
        .await
        .expect("server status");
    assert_eq!(server_status.status(), StatusCode::FORBIDDEN);

    let ticket = client
        .post(format!("{base}/api/ws-ticket"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .send()
        .await
        .expect("ticket");
    assert_eq!(ticket.status(), StatusCode::OK);
}

#[tokio::test]
async fn guard_upgrade_origin_rules() {
    let guard = AccessGuard::new(HOST_TOKEN);
    let host = HeaderValue::from_static("192.168.1.5:8443");
    let same_origin = HeaderValue::from_static("https://192.168.1.5:8443");
    let cross_site = HeaderValue::from_static("https://evil.example");
    let bearer = HeaderValue::from_static("Bearer test-host-token");

    guard
        .authorize_upgrade(None, Some(&bearer), Some(&same_origin), Some(&host))
        .expect("同源来源放行");
    assert_eq!(
        guard
            .authorize_upgrade(None, Some(&bearer), Some(&cross_site), Some(&host))
            .expect_err("跨站来源必须被拒")
            .code,
        ErrorCode::Forbidden
    );
}

#[tokio::test]
async fn settings_toggle_starts_and_stops_listener() {
    let app = setup().await;
    let port = free_port();
    let (status, body) = enable_remote(&app, port).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(remote_status(&app).await["running"], true);

    let client = https_client();
    let base = format!("https://127.0.0.1:{port}");
    wait_ready(&client, &base).await;

    let (status, body) = local_request(
        &app,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "remoteAccessEnabled": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let status = remote_status(&app).await;
    assert_eq!(status["running"], false);
    assert!(status["port"].is_null());

    let refused = https_client()
        .get(format!("{base}/api/health"))
        .send()
        .await;
    assert!(refused.is_err(), "关闭后不应再接受连接");
}

#[tokio::test]
async fn port_conflict_keeps_previous_listener() {
    let app = setup().await;
    let first_port = free_port();
    let (status, body) = enable_remote(&app, first_port).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let client = https_client();
    let first_base = format!("https://127.0.0.1:{first_port}");
    wait_ready(&client, &first_base).await;

    // 占用第二个端口，模拟端口冲突。
    let blocker = TcpListener::bind(("0.0.0.0", 0)).expect("blocker");
    let blocked_port = blocker.local_addr().expect("addr").port();

    let (status, body) = enable_remote(&app, blocked_port).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "CONSTRAINT_VIOLATION");

    let status = remote_status(&app).await;
    assert_eq!(status["running"], true);
    assert_eq!(
        status["port"].as_u64(),
        Some(first_port as u64),
        "冲突后旧监听必须保留"
    );

    let health = client
        .get(format!("{first_base}/api/health"))
        .send()
        .await
        .expect("old listener");
    assert_eq!(health.status(), StatusCode::OK);

    drop(blocker);
}

/// 起一个真实明文 HTTP 服务：WS 升级需要 hyper 连接提供的 upgrade 状态。
async fn spawn_plain_app(state: AppState) -> (u16, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, build_remote_app(state)).await;
    });
    (port, task)
}

fn ws_request(
    port: u16,
    ticket: Option<&str>,
    origin: &str,
    bearer: Option<&str>,
) -> Request<()> {
    let uri = ticket.map_or_else(
        || format!("ws://127.0.0.1:{port}/ws?roomId=1"),
        |ticket| format!("ws://127.0.0.1:{port}/ws?roomId=1&ticket={ticket}"),
    );
    let mut request = uri.into_client_request().expect("ws request");
    request.headers_mut().insert(
        header::ORIGIN,
        HeaderValue::from_str(origin).expect("origin"),
    );
    if let Some(bearer) = bearer {
        request.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(bearer).expect("bearer"),
        );
    }
    request
}

async fn ws_ticket(app: &TestApp) -> String {
    let (status, body) = local_request(app, Method::POST, "/api/ws-ticket", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["ticket"].as_str().expect("ticket").to_string()
}

#[tokio::test]
async fn remote_ws_upgrade_enforces_device_ticket_and_same_origin() {
    let app = setup().await;
    let (port, task) = spawn_plain_app(app.state.clone()).await;
    let origin = format!("http://127.0.0.1:{port}");

    // 主令牌不得从远程入口升级 WebSocket。
    let error = tokio_tungstenite::connect_async(ws_request(
        port,
        None,
        &origin,
        Some(&format!("Bearer {HOST_TOKEN}")),
    ))
    .await
    .expect_err("主令牌必须被拒");
    assert!(
        matches!(&error, WsError::Http(response) if response.status() == StatusCode::FORBIDDEN),
        "{error:?}"
    );

    // 跨站 Origin 即使持有有效票据也被拒。
    let cross_ticket = ws_ticket(&app).await;
    let error = tokio_tungstenite::connect_async(ws_request(
        port,
        Some(&cross_ticket),
        "http://evil.example",
        None,
    ))
    .await
    .expect_err("跨站来源必须被拒");
    assert!(
        matches!(&error, WsError::Http(response) if response.status() == StatusCode::FORBIDDEN),
        "{error:?}"
    );

    // 同源 + 有效票据完成升级。
    let same_ticket = ws_ticket(&app).await;
    let (stream, response) = tokio_tungstenite::connect_async(ws_request(
        port,
        Some(&same_ticket),
        &origin,
        None,
    ))
    .await
    .expect("同源升级成功");
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
    drop(stream);
    task.abort();
}

#[tokio::test]
async fn saved_settings_restore_listener_on_startup() {
    let app = setup().await;
    let port = free_port();
    let (status, body) = enable_remote(&app, port).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // 模拟进程重启：停掉旧监听，用同一数据库与 TLS 目录重新装配。
    let dir = app._dir.path().to_path_buf();
    app.state
        .remote_server
        .as_ref()
        .expect("remote server")
        .apply(false, port, build_remote_app(app.state.clone()))
        .await
        .expect("stop before restart");

    let db = Db::open(dir.join("moon.db")).await.expect("db");
    let restored = AppState::new_with_options(
        db,
        dir.join("sessions-restart"),
        AppStateOptions {
            adapter_factory: None,
            hub: None,
            access_guard: Some(AccessGuard::new(HOST_TOKEN)),
            remote_server: Some(Arc::new(RemoteServer::new(dir.join("tls")))),
        },
    )
    .await
    .expect("state");
    apply_remote_access(&restored).await.expect("restore");

    let status = restored
        .remote_server
        .as_ref()
        .expect("restored server")
        .status();
    assert!(status.running, "重启后应按已保存设置恢复监听");
    assert_eq!(status.port, Some(port));

    let client = https_client();
    let base = format!("https://127.0.0.1:{port}");
    wait_ready(&client, &base).await;
    let health = client
        .get(format!("{base}/api/health"))
        .send()
        .await
        .expect("health");
    assert_eq!(health.status(), StatusCode::OK);
}

#[tokio::test]
async fn certificate_failure_keeps_previous_listener() {
    let app = setup().await;
    let first_port = free_port();
    let (status, body) = enable_remote(&app, first_port).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let client = https_client();
    let first_base = format!("https://127.0.0.1:{first_port}");
    wait_ready(&client, &first_base).await;

    // 让证书重建失败：删除证书文件并用同名目录占位。
    let tls_dir = app._dir.path().join("tls");
    std::fs::remove_file(tls_dir.join("remote-cert.pem")).expect("remove cert");
    std::fs::create_dir(tls_dir.join("remote-cert.pem")).expect("block cert path");

    let second_port = free_port();
    let (status, body) = enable_remote(&app, second_port).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("证书")),
        "证书失败必须返回明确错误：{body}"
    );

    let status = remote_status(&app).await;
    assert_eq!(status["running"], true);
    assert_eq!(
        status["port"].as_u64(),
        Some(first_port as u64),
        "证书失败后旧监听必须保留"
    );
    assert!(status["error"].as_str().is_some_and(|value| !value.is_empty()));

    let health = client
        .get(format!("{first_base}/api/health"))
        .send()
        .await
        .expect("old listener");
    assert_eq!(health.status(), StatusCode::OK);

    // 同端口重复保存走 fast path：不重建证书，并清除上一次错误。
    let (status, body) = local_request(
        &app,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "remoteAccessEnabled": true, "remoteAccessPort": first_port })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let status = remote_status(&app).await;
    assert_eq!(status["running"], true);
    assert!(
        status["error"].is_null(),
        "同端口保存应清除上次错误：{status}"
    );
}
