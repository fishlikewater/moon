//! `moon` CLI 与 MCP stdio 服务的端到端测试。
//!
//! 每个用例启动真实 axum 服务、写入真实 `endpoint.json`，再以真实子进程调用
//! `moon`；不使用 oneshot，因为 CLI 通过 HTTP 端口访问。

use std::path::Path;
use std::process::Output;

use moon_server::access::AccessGuard;
use moon_server::db::Db;
use moon_server::domain::interaction::InteractionStatus;
use moon_server::store::runs::CreateRunInput;
use moon_server::store::{InteractionStore, RunStore};
use moon_server::{build_app, AppState, AppStateOptions};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::net::TcpListener;

/// 测试主令牌：64 位十六进制，与守卫形状一致。
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct TestServer {
    dir: TempDir,
    base_url: String,
    handle: tokio::task::JoinHandle<()>,
}

impl TestServer {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("moon.db")).await.unwrap();
        let state = AppState::new_with_options(
            db,
            dir.path().join("sessions"),
            AppStateOptions {
                adapter_factory: None,
                hub: None,
                access_guard: Some(AccessGuard::new(TOKEN)),
                remote_server: None,
            },
        )
        .await
        .unwrap();
        let router = build_app(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(
            dir.path().join("endpoint.json"),
            serde_json::to_string(&json!({ "port": port, "token": TOKEN })).unwrap(),
        )
        .unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Self {
            dir,
            base_url: format!("http://127.0.0.1:{port}"),
            handle,
        }
    }

    async fn api(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = reqwest::Client::new()
            .request(method, format!("{}{}", self.base_url, path))
            .bearer_auth(TOKEN);
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(serde_json::to_vec(&body).unwrap());
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        let value = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap()
        };
        (status, value)
    }

    /// 建一个智能体、一个房间与一条任务，返回 `(agent_id, room_id, task_id)`。
    async fn seed(&self) -> (i64, i64, i64) {
        let (status, agent) = self
            .api(
                reqwest::Method::POST,
                "/api/agents",
                Some(json!({
                    "name": "CLI 测试智能体",
                    "persona": "CLI 测试人设",
                    "harness": "fake",
                })),
            )
            .await;
        assert_eq!(status, 201, "create agent: {agent}");
        let agent_id = agent["id"].as_i64().unwrap();

        let (status, room) = self
            .api(
                reqwest::Method::POST,
                "/api/rooms",
                Some(json!({
                    "name": "CLI 测试房间",
                    "workspaceDir": self.dir.path().to_string_lossy(),
                    "memberIds": [agent_id],
                    "permissionMode": "auto",
                })),
            )
            .await;
        assert_eq!(status, 201, "create room: {room}");
        let room_id = room["id"].as_i64().unwrap();

        let (status, task) = self
            .api(
                reqwest::Method::POST,
                &format!("/api/rooms/{room_id}/tasks"),
                Some(json!({ "title": "CLI 测试任务" })),
            )
            .await;
        assert_eq!(status, 201, "create task: {task}");
        let task_id = task["id"].as_i64().unwrap();
        (agent_id, room_id, task_id)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn run_moon(data_dir: &Path, args: &[&str]) -> Output {
    run_moon_with_env(Some(data_dir), None, None, args).await
}

/// `data_dir` 为命令行参数；`env_data_dir` 为 `MOON_DATA_DIR`；`home` 覆盖
/// `USERPROFILE`/`HOME`，用于验证默认的 `~/.moon`。
async fn run_moon_with_env(
    data_dir: Option<&Path>,
    env_data_dir: Option<&Path>,
    home: Option<&Path>,
    args: &[&str],
) -> Output {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_moon"));
    if let Some(data_dir) = data_dir {
        command.arg("--data-dir").arg(data_dir);
    }
    command.env_remove("MOON_DATA_DIR");
    if let Some(env_data_dir) = env_data_dir {
        command.env("MOON_DATA_DIR", env_data_dir);
    }
    if let Some(home) = home {
        command.env("USERPROFILE", home).env("HOME", home);
    }
    command
        .args(args)
        .output()
        .await
        .expect("run moon")
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[tokio::test]
async fn status_reports_endpoint_and_health() {
    let server = TestServer::start().await;
    let output = run_moon(server.dir.path(), &["--json", "status"]).await;
    assert!(output.status.success(), "{}", stderr_text(&output));
    let value: Value = serde_json::from_str(&stdout_text(&output)).unwrap();
    assert_eq!(value["ok"], true);
    assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        value["dataDir"].as_str().unwrap(),
        server.dir.path().to_string_lossy()
    );
    let base_url = value["baseUrl"].as_str().unwrap();
    assert!(base_url.starts_with("http://127.0.0.1:"));
    assert!(base_url.ends_with(&format!(
        ":{}",
        server.base_url.rsplit(':').next().unwrap()
    )));
}

#[tokio::test]
async fn lists_rooms_agents_sessions_and_tasks() {
    let server = TestServer::start().await;
    let (_, room_id, task_id) = server.seed().await;

    let rooms = run_moon(server.dir.path(), &["--json", "rooms"]).await;
    assert!(rooms.status.success(), "{}", stderr_text(&rooms));
    let rooms: Value = serde_json::from_str(&stdout_text(&rooms)).unwrap();
    let names: Vec<&str> = rooms
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|room| room["name"].as_str())
        .collect();
    assert!(names.contains(&"CLI 测试房间"));

    let direct = run_moon(server.dir.path(), &["--json", "rooms", "--kind", "direct"]).await;
    assert!(direct.status.success(), "{}", stderr_text(&direct));
    assert_eq!(
        serde_json::from_str::<Value>(&stdout_text(&direct)).unwrap(),
        json!([])
    );

    let agents = run_moon(server.dir.path(), &["--json", "agents"]).await;
    assert!(agents.status.success(), "{}", stderr_text(&agents));
    let agents: Value = serde_json::from_str(&stdout_text(&agents)).unwrap();
    assert!(agents
        .as_array()
        .unwrap()
        .iter()
        .any(|agent| agent["name"] == "CLI 测试智能体"));

    let tasks = run_moon(
        server.dir.path(),
        &["--json", "tasks", &room_id.to_string()],
    )
    .await;
    assert!(tasks.status.success(), "{}", stderr_text(&tasks));
    let tasks: Value = serde_json::from_str(&stdout_text(&tasks)).unwrap();
    assert_eq!(tasks.as_array().unwrap().len(), 1);
    assert_eq!(tasks[0]["id"], task_id);
    assert_eq!(tasks[0]["title"], "CLI 测试任务");

    let sessions = run_moon(server.dir.path(), &["--json", "sessions"]).await;
    assert!(sessions.status.success(), "{}", stderr_text(&sessions));
    assert!(serde_json::from_str::<Value>(&stdout_text(&sessions))
        .unwrap()
        .is_array());

    let human = run_moon(server.dir.path(), &["rooms"]).await;
    assert!(human.status.success(), "{}", stderr_text(&human));
    assert!(stdout_text(&human).contains("CLI 测试房间"));
}

#[tokio::test]
async fn send_posts_user_message() {
    let server = TestServer::start().await;
    let (_, room_id, _) = server.seed().await;
    let output = run_moon(
        server.dir.path(),
        &["send", &room_id.to_string(), "你好", "CLI"],
    )
    .await;
    assert!(output.status.success(), "{}", stderr_text(&output));
    assert!(stdout_text(&output).contains("messageId="));
    assert!(stdout_text(&output).contains(&format!("roomId={room_id}")));

    let (status, messages) = server
        .api(
            reqwest::Method::GET,
            &format!("/api/rooms/{room_id}/messages"),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert!(messages
        .as_array()
        .unwrap()
        .iter()
        .any(|message| message["content"] == "你好 CLI"));
}

#[tokio::test]
async fn send_with_idempotency_key_replays_without_duplicate() {
    let server = TestServer::start().await;
    let (_, room_id, _) = server.seed().await;
    let room = room_id.to_string();
    let args = [
        "send",
        room.as_str(),
        "幂等",
        "CLI",
        "--idempotency-key",
        "cli-key-1",
    ];

    let first = run_moon(server.dir.path(), &args).await;
    assert!(first.status.success(), "{}", stderr_text(&first));
    assert!(!stdout_text(&first).contains("（重放）"));

    let replay = run_moon(server.dir.path(), &args).await;
    assert!(replay.status.success(), "{}", stderr_text(&replay));
    assert!(
        stdout_text(&replay).contains("（重放）"),
        "第二次应报告重放：{}",
        stdout_text(&replay)
    );

    let (status, messages) = server
        .api(
            reqwest::Method::GET,
            &format!("/api/rooms/{room_id}/messages"),
            None,
        )
        .await;
    assert_eq!(status, 200);
    let matched = messages
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| {
            message["senderType"] == "user" && message["content"] == "幂等 CLI"
        })
        .count();
    assert_eq!(matched, 1, "同键重复提交只能落一条消息：{messages}");

    // 参数只对 send 有效。
    let rejected = run_moon(
        server.dir.path(),
        &["agents", "--idempotency-key", "x"],
    )
    .await;
    assert_eq!(rejected.status.code(), Some(2));
    assert!(stderr_text(&rejected).contains("只用于 send"));
}

#[tokio::test]
async fn missing_endpoint_file_fails_with_readable_error() {
    let dir = tempfile::tempdir().unwrap();
    let output = run_moon(dir.path(), &["status"]).await;
    assert_eq!(output.status.code(), Some(1));
    let stderr = stderr_text(&output);
    assert!(stderr.contains("endpoint.json"), "{stderr}");
    assert!(
        stderr.contains(&dir.path().display().to_string()),
        "{stderr}"
    );
}

#[tokio::test]
async fn unreachable_server_fails_with_nonzero_exit() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    std::fs::write(
        dir.path().join("endpoint.json"),
        serde_json::to_string(&json!({ "port": port, "token": TOKEN })).unwrap(),
    )
    .unwrap();
    let output = run_moon(dir.path(), &["status"]).await;
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr_text(&output).contains(&format!("127.0.0.1:{port}")),
        "{}",
        stderr_text(&output)
    );
}

#[tokio::test]
async fn data_dir_argument_overrides_moon_data_dir_env() {
    let server = TestServer::start().await;
    let empty = tempfile::tempdir().unwrap();

    // --data-dir 指向真实服务目录，MOON_DATA_DIR 指向空目录：参数优先。
    let output = run_moon_with_env(
        Some(server.dir.path()),
        Some(empty.path()),
        None,
        &["--json", "status"],
    )
    .await;
    assert!(output.status.success(), "{}", stderr_text(&output));
    let value: Value = serde_json::from_str(&stdout_text(&output)).unwrap();
    assert_eq!(
        value["dataDir"].as_str().unwrap(),
        server.dir.path().to_string_lossy()
    );

    // 只给环境变量：使用 env 目录并报告其路径，而不是回落到 ~/.moon。
    let output = run_moon_with_env(None, Some(empty.path()), None, &["status"]).await;
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr_text(&output).contains(&empty.path().display().to_string()),
        "{}",
        stderr_text(&output)
    );
}

#[tokio::test]
async fn default_data_dir_is_home_moon() {
    let server = TestServer::start().await;
    let home = tempfile::tempdir().unwrap();
    let default_dir = home.path().join(".moon");
    std::fs::create_dir_all(&default_dir).unwrap();
    std::fs::copy(
        server.dir.path().join("endpoint.json"),
        default_dir.join("endpoint.json"),
    )
    .unwrap();

    // 没有 --data-dir 也没有 MOON_DATA_DIR：读取 $USERPROFILE/.moon。
    let output = run_moon_with_env(None, None, Some(home.path()), &["--json", "status"]).await;
    assert!(output.status.success(), "{}", stderr_text(&output));
    let value: Value = serde_json::from_str(&stdout_text(&output)).unwrap();
    assert_eq!(
        value["dataDir"].as_str().unwrap(),
        default_dir.to_string_lossy()
    );
}

#[tokio::test]
async fn http_failure_and_usage_errors_have_expected_exit_codes() {
    let server = TestServer::start().await;

    // 服务端 404：退出码 1，错误文本带服务端消息与 HTTP 状态。
    let output = run_moon(server.dir.path(), &["tasks", "999999"]).await;
    assert_eq!(output.status.code(), Some(1));
    let stderr = stderr_text(&output);
    assert!(stderr.contains("HTTP 404"), "{stderr}");
    assert!(stderr.contains("房间不存在"), "{stderr}");

    // 用法错误：退出码 2，令牌/远程地址参数直接被拒。
    for args in [
        vec!["--token", "abc", "status"],
        vec!["--base-url", "http://evil.example", "status"],
        vec!["tasks", "abc"],
        vec![],
    ] {
        let output = run_moon(server.dir.path(), &args).await;
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?} stderr: {}",
            stderr_text(&output)
        );
    }
    let token_flag = run_moon(server.dir.path(), &["--token", "abc", "status"]).await;
    assert!(stderr_text(&token_flag).contains("--token"));
    let base_url_flag =
        run_moon(server.dir.path(), &["--base-url", "http://evil.example", "status"]).await;
    assert!(stderr_text(&base_url_flag).contains("--base-url"));
}

#[tokio::test]
async fn output_never_contains_token() {
    let server = TestServer::start().await;
    let (_, room_id, _) = server.seed().await;
    let room_id = room_id.to_string();
    let cases: Vec<Vec<&str>> = vec![
        vec!["--json", "status"],
        vec!["--json", "rooms"],
        vec!["--json", "agents"],
        vec!["--json", "tasks", room_id.as_str()],
        vec!["--json", "sessions"],
        vec!["send", room_id.as_str(), "令牌检查"],
        // 失败路径同样要检查：404 响应体与错误文本不含令牌。
        vec!["tasks", "999999"],
    ];
    for args in cases {
        let output = run_moon(server.dir.path(), &args).await;
        let combined = format!("{}{}", stdout_text(&output), stderr_text(&output));
        assert!(
            !combined.contains(TOKEN),
            "token leaked by {args:?}: {combined}"
        );
    }
    let _ = room_id;
}

struct McpSession {
    child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    stdout: tokio::io::BufReader<tokio::process::ChildStdout>,
}

impl McpSession {
    async fn start(data_dir: &Path) -> Self {
        let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_moon"))
            .arg("--data-dir")
            .arg(data_dir)
            .arg("mcp")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn moon mcp");
        let stdin = child.stdin.take().unwrap();
        let stdout = tokio::io::BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
        }
    }

    async fn write_raw(&mut self, raw: &str) {
        use tokio::io::AsyncWriteExt;
        self.stdin.write_all(raw.as_bytes()).await.unwrap();
        self.stdin.write_all(b"\n").await.unwrap();
        self.stdin.flush().await.unwrap();
    }

    async fn send(&mut self, value: &Value) {
        let line = serde_json::to_string(value).unwrap();
        self.write_raw(&line).await;
    }

    async fn read_response(&mut self) -> Value {
        use tokio::io::AsyncBufReadExt;
        let mut line = String::new();
        let read = self.stdout.read_line(&mut line).await.unwrap();
        assert!(read > 0, "moon mcp closed stdout");
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("非 JSON 响应行：{line} ({error})"))
    }

    async fn request(&mut self, value: &Value) -> Value {
        self.send(value).await;
        self.read_response().await
    }

    async fn initialize(&mut self) -> Value {
        let response = self
            .request(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": { "name": "cli-mcp-test", "version": "1.0" },
                },
            }))
            .await;
        self.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await;
        response
    }

    async fn call_tool(&mut self, id: i64, name: &str, arguments: Value) -> Value {
        self.request(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        }))
        .await
    }
}

impl Drop for McpSession {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

fn tool_text(response: &Value) -> Value {
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("缺少工具文本：{response}"));
    serde_json::from_str(text).unwrap_or_else(|error| panic!("工具文本不是 JSON：{text} ({error})"))
}

#[tokio::test]
async fn mcp_initialize_and_tools_list() {
    let server = TestServer::start().await;
    let mut mcp = McpSession::start(server.dir.path()).await;

    let init = mcp.initialize().await;
    assert_eq!(init["jsonrpc"], "2.0");
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert_eq!(init["result"]["serverInfo"]["name"], "moon");
    assert_eq!(
        init["result"]["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );

    // notifications/initialized 不产生响应：下一个响应的 id 必须是 ping 的 2。
    let ping = mcp
        .request(&json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
        .await;
    assert_eq!(ping["id"], 2, "initialized 通知不应产生响应：{ping}");
    assert_eq!(ping["result"], json!({}));

    let list = mcp
        .request(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }))
        .await;
    let tools = list["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(
        names,
        vec![
            "moon_status",
            "moon_list_rooms",
            "moon_list_agents",
            "moon_list_tasks",
            "moon_list_sessions",
            "moon_send_message",
            "moon_report",
            "moon_ask",
            "moon_list_memories",
            "moon_add_memory",
            "moon_revoke_memory",
        ]
    );
    let by_name = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("缺少工具 {name}"))
    };
    assert_eq!(
        by_name("moon_list_tasks")["inputSchema"]["required"],
        json!(["roomId"])
    );
    assert_eq!(
        by_name("moon_list_rooms")["inputSchema"]["properties"]["kind"]["enum"],
        json!(["group", "direct"])
    );
    assert_eq!(
        by_name("moon_send_message")["inputSchema"]["required"],
        json!(["roomId", "content"])
    );
    assert_eq!(
        by_name("moon_send_message")["inputSchema"]["properties"]["idempotencyKey"]
            ["maxLength"],
        128
    );
    assert_eq!(
        by_name("moon_add_memory")["inputSchema"]["required"],
        json!(["agentId", "content"])
    );
    assert_eq!(
        by_name("moon_revoke_memory")["inputSchema"]["required"],
        json!(["agentId", "entryId"])
    );
    assert_eq!(
        by_name("moon_list_memories")["inputSchema"]["properties"]["includeRevoked"]
            ["type"],
        "boolean"
    );
    assert_eq!(
        by_name("moon_add_memory")["inputSchema"]["properties"]["content"]["maxLength"],
        2000
    );
    assert_eq!(
        by_name("moon_revoke_memory")["inputSchema"]["properties"]["reason"]["maxLength"],
        500
    );
}

#[tokio::test]
async fn mcp_tool_calls_return_real_data() {
    let server = TestServer::start().await;
    let (_, room_id, task_id) = server.seed().await;
    let mut mcp = McpSession::start(server.dir.path()).await;
    mcp.initialize().await;

    let status = mcp.call_tool(2, "moon_status", json!({})).await;
    assert_eq!(status["result"]["isError"], false);
    let status = tool_text(&status);
    assert_eq!(status["ok"], true);
    assert!(status["baseUrl"]
        .as_str()
        .unwrap()
        .starts_with("http://127.0.0.1:"));

    let rooms = mcp.call_tool(3, "moon_list_rooms", json!({})).await;
    assert_eq!(rooms["result"]["isError"], false);
    let rooms = tool_text(&rooms);
    assert!(rooms
        .as_array()
        .unwrap()
        .iter()
        .any(|room| room["name"] == "CLI 测试房间"));

    let direct = mcp
        .call_tool(4, "moon_list_rooms", json!({ "kind": "direct" }))
        .await;
    assert_eq!(tool_text(&direct), json!([]));

    let agents = mcp.call_tool(5, "moon_list_agents", json!({})).await;
    assert_eq!(agents["result"]["isError"], false);
    assert!(tool_text(&agents)
        .as_array()
        .unwrap()
        .iter()
        .any(|agent| agent["name"] == "CLI 测试智能体"));

    let tasks = mcp
        .call_tool(6, "moon_list_tasks", json!({ "roomId": room_id }))
        .await;
    assert_eq!(tasks["result"]["isError"], false);
    let tasks = tool_text(&tasks);
    assert_eq!(tasks.as_array().unwrap().len(), 1);
    assert_eq!(tasks[0]["id"], task_id);

    // 数字字符串形式的 roomId 也接受。
    let tasks_as_string = mcp
        .call_tool(7, "moon_list_tasks", json!({ "roomId": room_id.to_string() }))
        .await;
    assert_eq!(tasks_as_string["result"]["isError"], false);
    assert_eq!(tool_text(&tasks_as_string)[0]["id"], task_id);

    let sessions = mcp.call_tool(8, "moon_list_sessions", json!({})).await;
    assert_eq!(sessions["result"]["isError"], false);
    assert!(tool_text(&sessions).is_array());

    let sent = mcp
        .call_tool(
            9,
            "moon_send_message",
            json!({ "roomId": room_id, "content": "来自 MCP" }),
        )
        .await;
    assert_eq!(sent["result"]["isError"], false);
    assert_eq!(tool_text(&sent)["status"], 202);
    let (status, messages) = server
        .api(
            reqwest::Method::GET,
            &format!("/api/rooms/{room_id}/messages"),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert!(messages
        .as_array()
        .unwrap()
        .iter()
        .any(|message| message["content"] == "来自 MCP"));
}

#[tokio::test]
async fn memory_tools_and_cli_roundtrip() {
    let server = TestServer::start().await;
    let (agent_id, _, _) = server.seed().await;
    let agent = agent_id.to_string();

    let added = run_moon(
        server.dir.path(),
        &["--json", "memory", "add", &agent, "偏好", "中文"],
    )
    .await;
    assert!(added.status.success(), "{}", stderr_text(&added));
    let added: Value = serde_json::from_str(&stdout_text(&added)).unwrap();
    let entry_id = added["id"].as_i64().unwrap();
    assert_eq!(added["content"], "偏好 中文");
    assert_eq!(added["source"], "cli");

    let mut mcp = McpSession::start(server.dir.path()).await;
    mcp.initialize().await;
    let listed = mcp
        .call_tool(2, "moon_list_memories", json!({ "agentId": agent_id }))
        .await;
    assert_eq!(listed["result"]["isError"], false);
    assert_eq!(tool_text(&listed).as_array().unwrap().len(), 1);

    let mcp_added = mcp
        .call_tool(
            3,
            "moon_add_memory",
            json!({ "agentId": agent_id, "content": "来自 MCP" }),
        )
        .await;
    assert_eq!(mcp_added["result"]["isError"], false);
    assert_eq!(tool_text(&mcp_added)["status"], 201);
    assert_eq!(tool_text(&mcp_added)["body"]["source"], "agent");

    let entry = entry_id.to_string();
    let revoked = run_moon(
        server.dir.path(),
        &[
            "--json",
            "memory",
            "revoke",
            &agent,
            &entry,
            "--reason",
            "过期",
        ],
    )
    .await;
    assert!(revoked.status.success(), "{}", stderr_text(&revoked));
    let revoked: Value = serde_json::from_str(&stdout_text(&revoked)).unwrap();
    assert!(revoked["revokedAt"].as_i64().is_some());
    assert_eq!(revoked["revokeReason"], "过期");

    let all = run_moon(
        server.dir.path(),
        &["--json", "memory", "list", &agent, "--include-revoked"],
    )
    .await;
    assert!(all.status.success(), "{}", stderr_text(&all));
    let all: Value = serde_json::from_str(&stdout_text(&all)).unwrap();
    assert_eq!(all.as_array().unwrap().len(), 2);

    let active = run_moon(
        server.dir.path(),
        &["--json", "memory", "list", &agent],
    )
    .await;
    assert!(active.status.success(), "{}", stderr_text(&active));
    let active: Value = serde_json::from_str(&stdout_text(&active)).unwrap();
    assert_eq!(active.as_array().unwrap().len(), 1);
    assert_eq!(active[0]["content"], "来自 MCP");
}

#[tokio::test]
async fn mcp_send_message_replays_same_idempotency_key() {
    let server = TestServer::start().await;
    let (_, room_id, _) = server.seed().await;
    let mut mcp = McpSession::start(server.dir.path()).await;
    mcp.initialize().await;

    let first = mcp
        .call_tool(
            2,
            "moon_send_message",
            json!({
                "roomId": room_id,
                "content": "MCP 幂等",
                "idempotencyKey": "mcp-key-1",
            }),
        )
        .await;
    assert_eq!(first["result"]["isError"], false);
    assert_eq!(tool_text(&first)["status"], 202);
    assert_eq!(tool_text(&first)["body"]["idempotentReplay"], false);

    let replay = mcp
        .call_tool(
            3,
            "moon_send_message",
            json!({
                "roomId": room_id,
                "content": "MCP 幂等",
                "idempotencyKey": "mcp-key-1",
            }),
        )
        .await;
    assert_eq!(replay["result"]["isError"], false);
    assert_eq!(tool_text(&replay)["status"], 200);
    assert_eq!(tool_text(&replay)["body"]["idempotentReplay"], true);

    let (status, messages) = server
        .api(
            reqwest::Method::GET,
            &format!("/api/rooms/{room_id}/messages"),
            None,
        )
        .await;
    assert_eq!(status, 200);
    let matched = messages
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| {
            message["senderType"] == "user" && message["content"] == "MCP 幂等"
        })
        .count();
    assert_eq!(matched, 1, "同键重复提交只能落一条消息：{messages}");

    let invalid = mcp
        .call_tool(
            4,
            "moon_send_message",
            json!({
                "roomId": room_id,
                "content": "MCP 幂等",
                "idempotencyKey": "",
            }),
        )
        .await;
    assert_eq!(invalid["error"]["code"], -32602);
}

#[tokio::test]
async fn mcp_unknown_method_and_unknown_tool_are_protocol_errors() {
    let server = TestServer::start().await;
    let mut mcp = McpSession::start(server.dir.path()).await;
    mcp.initialize().await;

    let unknown_method = mcp
        .request(&json!({ "jsonrpc": "2.0", "id": 2, "method": "moon/nope" }))
        .await;
    assert_eq!(unknown_method["error"]["code"], -32601);
    assert!(unknown_method["error"]["message"]
        .as_str()
        .unwrap()
        .contains("moon/nope"));

    let unknown_tool = mcp.call_tool(3, "moon_missing", json!({})).await;
    assert_eq!(unknown_tool["error"]["code"], -32602);
    assert!(unknown_tool["error"]["message"]
        .as_str()
        .unwrap()
        .contains("moon_missing"));

    let missing_room = mcp.call_tool(4, "moon_list_tasks", json!({})).await;
    assert_eq!(missing_room["error"]["code"], -32602);
    assert!(missing_room["error"]["message"]
        .as_str()
        .unwrap()
        .contains("roomId"));

    let bad_room = mcp
        .call_tool(5, "moon_list_tasks", json!({ "roomId": "abc" }))
        .await;
    assert_eq!(bad_room["error"]["code"], -32602);

    let empty_content = mcp
        .call_tool(
            6,
            "moon_send_message",
            json!({ "roomId": 1, "content": "   " }),
        )
        .await;
    assert_eq!(empty_content["error"]["code"], -32602);

    let bad_kind = mcp
        .call_tool(7, "moon_list_rooms", json!({ "kind": "all" }))
        .await;
    assert_eq!(bad_kind["error"]["code"], -32602);
}

#[tokio::test]
async fn mcp_tool_failure_sets_is_error() {
    let server = TestServer::start().await;
    let mut mcp = McpSession::start(server.dir.path()).await;
    mcp.initialize().await;

    let failed = mcp
        .call_tool(2, "moon_list_tasks", json!({ "roomId": 999_999 }))
        .await;
    assert!(
        failed.get("error").is_none(),
        "工具失败不应是协议错误：{failed}"
    );
    assert_eq!(failed["result"]["isError"], true);
    let text = failed["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("房间不存在"), "{text}");
}

#[tokio::test]
async fn mcp_invalid_json_returns_parse_error() {
    let server = TestServer::start().await;
    let mut mcp = McpSession::start(server.dir.path()).await;
    mcp.write_raw("{not json").await;
    let response = mcp.read_response().await;
    assert_eq!(response["jsonrpc"], "2.0");
    assert_eq!(response["id"], Value::Null);
    assert_eq!(response["error"]["code"], -32700);
}

#[tokio::test]
async fn mcp_default_protocol_version_and_invalid_requests() {
    let server = TestServer::start().await;
    let mut mcp = McpSession::start(server.dir.path()).await;

    // 客户端未声明版本：回退到 2024-11-05。
    let init = mcp
        .request(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }))
        .await;
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05");

    // 非对象请求：id null + -32600。
    mcp.write_raw("[1,2,3]").await;
    let response = mcp.read_response().await;
    assert_eq!(response["id"], Value::Null);
    assert_eq!(response["error"]["code"], -32600);

    // 带 id 但缺 method：id 原样回传 + -32600。
    mcp.write_raw(r#"{"jsonrpc":"2.0","id":7}"#).await;
    let response = mcp.read_response().await;
    assert_eq!(response["id"], 7);
    assert_eq!(response["error"]["code"], -32600);
}

#[tokio::test]
async fn mcp_output_never_contains_token() {
    let server = TestServer::start().await;
    let (_, room_id, _) = server.seed().await;
    let mut mcp = McpSession::start(server.dir.path()).await;
    mcp.initialize().await;

    let responses = vec![
        mcp.call_tool(2, "moon_status", json!({})).await,
        mcp.call_tool(3, "moon_list_agents", json!({})).await,
        mcp.call_tool(4, "moon_list_tasks", json!({ "roomId": room_id }))
            .await,
        mcp.call_tool(5, "moon_list_tasks", json!({ "roomId": 999_999 }))
            .await,
        mcp.request(&json!({ "jsonrpc": "2.0", "id": 6, "method": "nope" }))
            .await,
    ];
    for response in responses {
        let text = serde_json::to_string(&response).unwrap();
        assert!(!text.contains(TOKEN), "token leaked: {text}");
    }
}

#[tokio::test]
async fn cli_report_and_ask_roundtrip() {
    let server = TestServer::start().await;
    let (agent_id, room_id, _task_id) = server.seed().await;
    let db = Db::open(server.dir.path().join("moon.db")).await.unwrap();
    let run_id = RunStore::new(db.clone())
        .create(CreateRunInput {
            room_id,
            agent_id,
            task_id: None,
            prompt: "CLI 控制面测试".to_string(),
            model_id: None,
            model_price_micros: None,
        })
        .await
        .unwrap()
        .id;
    let run_arg = run_id.to_string();

    let report = run_moon(
        server.dir.path(),
        &[
            "--json",
            "report",
            "ready",
            "--summary",
            "可以验收",
            "--run",
            &run_arg,
        ],
    )
    .await;
    assert!(report.status.success(), "{}", stderr_text(&report));
    let value: Value = serde_json::from_str(&stdout_text(&report)).unwrap();
    assert_eq!(value["state"], "ready");
    assert_eq!(value["runId"], run_id);

    let child = tokio::process::Command::new(env!("CARGO_BIN_EXE_moon"))
        .arg("--data-dir")
        .arg(server.dir.path())
        .arg("ask")
        .arg("继续吗？")
        .args(["--option", "继续", "--option", "停止"])
        .arg("--run")
        .arg(&run_arg)
        .args(["--timeout", "60"])
        .env_remove("MOON_DATA_DIR")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn moon ask");

    let store = InteractionStore::new(db);
    let mut request_id = None;
    for _ in 0..100 {
        if let Some(record) = store
            .list(room_id, &[InteractionStatus::Pending])
            .await
            .unwrap()
            .into_iter()
            .find(|record| record.run_id == run_id)
        {
            request_id = Some(record.request.id);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let request_id = request_id.expect("moon ask 应创建待回答提问");

    let (status, _) = server
        .api(
            reqwest::Method::POST,
            &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
            Some(json!({
                "interactionId": request_id,
                "action": "select",
                "optionId": "option-1",
            })),
        )
        .await;
    assert_eq!(status, 200);

    let output = child.wait_with_output().await.unwrap();
    assert!(output.status.success(), "{}", stderr_text(&output));
    assert_eq!(stdout_text(&output).trim(), "继续");
}

#[tokio::test]
async fn moon_server_binary_dispatches_cli_commands() {
    let server = TestServer::start().await;
    let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_moon-server"))
        .arg("--data-dir")
        .arg(server.dir.path())
        .args(["status", "--json"])
        .env_remove("MOON_DATA_DIR")
        .output()
        .await
        .expect("run moon-server CLI");
    assert!(output.status.success(), "{}", stderr_text(&output));
    let value: Value = serde_json::from_str(&stdout_text(&output)).unwrap();
    assert_eq!(value["ok"], true);
}
