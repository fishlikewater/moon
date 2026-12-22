//! Moon 桌面端入口：同进程启动 axum 后端，再创建 Tauri 窗口。
//!
//! 不启动 Node sidecar；数据库与会话存储位于用户主目录 `~/.moon`。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::db::Db;
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::services::remote_server::{RemoteServer, TLS_DIR_NAME};
use moon_server::{build_app, AppState, AppStateOptions};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

/// 开发调试用 fake harness：产出成功回复与会话 ID，便于在无模型额度时
/// 走通桌面端「运行 → 会话面板归档/删除」流程。
struct DesktopFakeAdapter {
    counter: Arc<AtomicU64>,
}

impl HarnessAdapter for DesktopFakeAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        let session_id = input
            .session
            .and_then(|session| session.harness_session_id)
            .unwrap_or_else(|| {
                format!(
                    "fake-session-{}",
                    self.counter.fetch_add(1, Ordering::SeqCst) + 1
                )
            });
        let text = "fake harness 已完成本次运行。".to_string();
        let events = vec![
            Ok(RunEvent::Session(session_id)),
            Ok(RunEvent::TextDelta(text.clone())),
            Ok(RunEvent::Final(text)),
        ];
        Box::pin(tokio_stream::iter(events))
    }
}

/// 仅在 `MOON_FAKE_HARNESS=1` 时接管 fake 智能体；其余 harness 行为不变。
fn desktop_adapter_factory(db: &Db) -> Option<AdapterFactory> {
    if std::env::var("MOON_FAKE_HARNESS").ok().as_deref() != Some("1") {
        return None;
    }
    let counter = Arc::new(AtomicU64::new(0));
    let default_factory = moon_server::adapters::default_adapter_factory(
        moon_server::store::CustomHarnessStore::new(db.clone()),
        moon_server::store::ApiProviderStore::new(db.clone()),
    );
    Some(Arc::new(move |agent: &Agent| {
        if agent.harness == HarnessKind::Fake {
            return Ok(Arc::new(DesktopFakeAdapter {
                counter: Arc::clone(&counter),
            }) as Arc<dyn HarnessAdapter>);
        }
        default_factory(agent)
    }))
}

fn main() {
    // macOS 从 Finder 启动时 PATH 不含 Homebrew/nvm；必须先合并再创建
    // 任何子进程或解析 harness 命令。
    moon_server::process::augment_process_path();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            let resource_dir = app.path().resource_dir()?;
            std::env::set_var("MOON_RESOURCE_DIR", resource_dir);

            // 数据根在用户主目录 ~/.moon；升级首启把旧 AppData 目录整体
            // 搬移过去，失败直接阻断启动（迁移错误含手动搬迁指引）。
            let legacy_dir = app.path().app_local_data_dir()?;
            let data_dir = moon_server::config::home_data_dir();
            std::fs::create_dir_all(&data_dir)?;
            moon_server::migration::migrate_legacy_desktop_data(&legacy_dir, &data_dir)?;
            let db_path = data_dir.join("moon.db");
            let storage_root = data_dir.join("harness-sessions");

            let db = tauri::async_runtime::block_on(Db::open(&db_path))?;
            // 先绑定端口再加载守卫：端点文件里的 `port` 必须是实际监听端口。
            let listener = tauri::async_runtime::block_on(TcpListener::bind(("127.0.0.1", 0)))?;
            let port = listener.local_addr()?.port();
            let endpoint_path = data_dir.join(moon_server::access::ENDPOINT_FILE_NAME);
            let guard = moon_server::access::load_or_create(&endpoint_path, port)?;
            let remote_server = Arc::new(RemoteServer::new(data_dir.join(TLS_DIR_NAME)));
            let state = tauri::async_runtime::block_on(AppState::new_with_options(
                db.clone(),
                storage_root,
                AppStateOptions {
                    adapter_factory: desktop_adapter_factory(&db),
                    hub: None,
                    access_guard: Some(guard.clone()),
                    remote_server: Some(remote_server),
                },
            ))?;
            let remote_state = state.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = axum::serve(listener, build_app(state)).await {
                    eprintln!("Moon 后端已停止：{error}");
                }
            });
            // 远程监听按已保存设置恢复；失败只告警，不阻断本机使用。
            tauri::async_runtime::spawn(async move {
                if let Err(error) = moon_server::apply_remote_access(&remote_state).await {
                    tracing::warn!(%error, "远程访问未能按设置启动");
                }
            });
            tracing::info!(
                port,
                db = %db_path.display(),
                endpoint = %endpoint_path.display(),
                "Moon desktop backend ready"
            );

            // 页面脚本先于前端代码执行；client/ws 从这里读取本机 API 地址与
            // 访问令牌。令牌固定为十六进制，拼进脚本字面量无需转义。
            let token = guard.token();
            debug_assert!(
                token.chars().all(|character| character.is_ascii_hexdigit()),
                "访问令牌必须是十六进制字符串"
            );
            let script = format!(
                "window.__MOON_API_BASE__ = \"http://127.0.0.1:{port}\"; window.__MOON_API_TOKEN__ = \"{token}\";"
            );
            WebviewWindowBuilder::new(
                app.handle(),
                "main",
                WebviewUrl::App("index.html".into()),
            )
            .title("Moon 开发工作台")
            .inner_size(1440.0, 900.0)
            .min_inner_size(1100.0, 700.0)
            .decorations(false)
            .initialization_script(&script)
            .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Moon 桌面端启动失败");
}
