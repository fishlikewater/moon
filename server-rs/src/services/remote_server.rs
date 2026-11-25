//! 远程访问监听：自签名证书、TLS 服务生命周期与运行状态。
//!
//! 证书落在数据目录 `tls/` 下；私钥只写文件，不写日志、不进 API 响应。
//! 监听固定绑定 `0.0.0.0` 并强制 TLS，本机 `127.0.0.1` 监听不受影响。

use std::net::{Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use axum::Router;
use axum_server::tls_rustls::RustlsConfig;
use axum_server::Handle;
use chrono::Datelike;
use rcgen::{CertificateParams, DnType, KeyPair};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::domain::now_ms;
use crate::error::{AppError, AppResult, ErrorCode};

/// 证书与私钥所在的数据目录名。
pub const TLS_DIR_NAME: &str = "tls";
const CERT_FILE_NAME: &str = "remote-cert.pem";
const KEY_FILE_NAME: &str = "remote-key.pem";
const META_FILE_NAME: &str = "remote-meta.json";
/// 自签名证书有效期：十年。
const CERT_VALID_DAYS: i64 = 3_650;
/// 进入续期窗口后重新生成证书。
const RENEW_BEFORE_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// 关闭监听时等待任务退出的上限。
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

/// 远程监听运行态；只暴露公钥信息。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteServerStatus {
    pub running: bool,
    pub port: Option<u16>,
    pub addresses: Vec<String>,
    pub fingerprint: Option<String>,
    pub not_after: Option<String>,
    pub error: Option<String>,
}

/// 证书材料；只在服务内部流转。
#[derive(Debug, Clone)]
struct TlsMaterial {
    cert_pem: String,
    key_pem: String,
    fingerprint: String,
    not_after: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CertMeta {
    fingerprint: String,
    not_after: String,
    expires_at: i64,
}

struct Running {
    port: u16,
    addresses: Vec<String>,
    fingerprint: String,
    not_after: String,
    handle: Handle<SocketAddr>,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
struct Runtime {
    running: Option<Running>,
    last_error: Option<String>,
}

/// 远程 TLS 监听的唯一所有者：启停、证书与状态都在这里。
pub struct RemoteServer {
    tls_dir: PathBuf,
    runtime: Mutex<Runtime>,
}

impl RemoteServer {
    pub fn new(tls_dir: PathBuf) -> Self {
        Self {
            tls_dir,
            runtime: Mutex::new(Runtime::default()),
        }
    }

    /// 当前运行态；未运行时带上次启动错误（若有）。
    pub fn status(&self) -> RemoteServerStatus {
        let runtime = self.lock();
        status_from_runtime(&runtime)
    }

    /// 按设置应用监听：关闭即停止；同端口运行中则不动；否则先起新监听再停旧的。
    pub async fn apply(&self, enabled: bool, port: u16, app: Router) -> AppResult<RemoteServerStatus> {
        if !enabled {
            self.stop().await;
            return Ok(self.status());
        }
        {
            let mut runtime = self.lock();
            if let Some(running) = &runtime.running {
                if running.port == port {
                    // 保存成功即视为一次有效应用：清掉上一次失败留下的错误。
                    runtime.last_error = None;
                    return Ok(status_from_runtime(&runtime));
                }
            }
        }
        match self.build_running(port, app).await {
            Ok(running) => {
                let previous = {
                    let mut runtime = self.lock();
                    runtime.last_error = None;
                    runtime.running.replace(running)
                };
                if let Some(previous) = previous {
                    shutdown_running(previous).await;
                }
                Ok(self.status())
            }
            Err(error) => {
                // 新监听失败时旧监听保持不变，只记录错误。
                self.lock().last_error = Some(error.message.clone());
                Err(error)
            }
        }
    }

    async fn build_running(&self, port: u16, app: Router) -> AppResult<Running> {
        install_rustls_provider();
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).map_err(|error| {
            AppError::with_source(
                ErrorCode::ConstraintViolation,
                format!("远程端口 {port} 无法监听（可能已被占用）"),
                error,
            )
        })?;
        let actual_port = listener
            .local_addr()
            .map_err(|error| {
                AppError::with_source(ErrorCode::InternalError, "无法读取远程监听地址", error)
            })?
            .port();
        let material = self.ensure_certificate()?;
        let config = RustlsConfig::from_pem(
            material.cert_pem.into_bytes(),
            material.key_pem.into_bytes(),
        )
        .await
        .map_err(|error| {
            AppError::with_source(ErrorCode::InternalError, "远程访问证书加载失败", error)
        })?;
        let server = axum_server::from_tcp_rustls(listener, config).map_err(|error| {
            AppError::with_source(ErrorCode::InternalError, "无法创建远程 TLS 监听", error)
        })?;
        let handle: Handle<SocketAddr> = Handle::new();
        let task_handle = handle.clone();
        let task = tokio::spawn(async move {
            if let Err(error) = server
                .handle(task_handle)
                .serve(app.into_make_service())
                .await
            {
                tracing::warn!(%error, "远程访问监听已停止");
            }
        });

        Ok(Running {
            port: actual_port,
            addresses: remote_addresses(actual_port),
            fingerprint: material.fingerprint,
            not_after: material.not_after,
            handle,
            task,
        })
    }

    async fn stop(&self) {
        let running = self.lock().running.take();
        if let Some(running) = running {
            shutdown_running(running).await;
        }
    }

    /// 生成或复用证书；文件缺失、元数据损坏或临近过期都会重新生成。
    fn ensure_certificate(&self) -> AppResult<TlsMaterial> {
        std::fs::create_dir_all(&self.tls_dir).map_err(|error| {
            AppError::with_source(
                ErrorCode::InternalError,
                format!("无法创建证书目录：{}", self.tls_dir.display()),
                error,
            )
        })?;
        if let Some(material) = read_reusable_certificate(&self.tls_dir)? {
            return Ok(material);
        }
        generate_certificate(&self.tls_dir)
    }

    fn lock(&self) -> MutexGuard<'_, Runtime> {
        self.runtime
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

async fn shutdown_running(running: Running) {
    running.handle.shutdown();
    let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, running.task).await;
}

fn status_from_runtime(runtime: &Runtime) -> RemoteServerStatus {
    match &runtime.running {
        Some(running) => RemoteServerStatus {
            running: true,
            port: Some(running.port),
            addresses: running.addresses.clone(),
            fingerprint: Some(running.fingerprint.clone()),
            not_after: Some(running.not_after.clone()),
            error: runtime.last_error.clone(),
        },
        None => RemoteServerStatus {
            running: false,
            port: None,
            addresses: Vec::new(),
            fingerprint: None,
            not_after: None,
            error: runtime.last_error.clone(),
        },
    }
}

/// 证书 SAN：本机回环、主机名与出口 IPv4；全部去重保序。
pub fn certificate_sans() -> Vec<String> {
    let mut hosts = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    if let Ok(name) = std::env::var("COMPUTERNAME") {
        let name = name.trim();
        if !name.is_empty() && !hosts.iter().any(|host| host == name) {
            hosts.push(name.to_string());
        }
    }
    if let Some(ip) = outbound_ipv4() {
        let text = ip.to_string();
        if !hosts.iter().any(|host| host == &text) {
            hosts.push(text);
        }
    }
    hosts
}

fn remote_addresses(port: u16) -> Vec<String> {
    certificate_sans()
        .into_iter()
        .map(|host| format!("https://{host}:{port}"))
        .collect()
}

/// 通过默认路由探测出口 IPv4；失败时只保留回环与主机名。
fn outbound_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(("8.8.8.8", 80)).ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some(ip),
        std::net::IpAddr::V6(_) => None,
    }
}

fn read_reusable_certificate(dir: &Path) -> AppResult<Option<TlsMaterial>> {
    let meta_path = dir.join(META_FILE_NAME);
    let Some(meta) = std::fs::read_to_string(&meta_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<CertMeta>(&raw).ok())
    else {
        return Ok(None);
    };
    if meta.expires_at - RENEW_BEFORE_MS <= now_ms() {
        return Ok(None);
    }
    let cert_pem = match std::fs::read_to_string(dir.join(CERT_FILE_NAME)) {
        Ok(text) => text,
        Err(_) => return Ok(None),
    };
    let key_pem = match std::fs::read_to_string(dir.join(KEY_FILE_NAME)) {
        Ok(text) => text,
        Err(_) => return Ok(None),
    };
    Ok(Some(TlsMaterial {
        cert_pem,
        key_pem,
        fingerprint: meta.fingerprint,
        not_after: meta.not_after,
    }))
}

fn generate_certificate(dir: &Path) -> AppResult<TlsMaterial> {
    let sans = certificate_sans();
    let mut params = CertificateParams::new(sans).map_err(|error| {
        AppError::with_source(ErrorCode::InternalError, "无法创建证书参数", error)
    })?;
    params
        .distinguished_name
        .push(DnType::CommonName, "Moon Remote");
    let expires_at = now_ms() + CERT_VALID_DAYS * 24 * 60 * 60 * 1000;
    // chrono 未启用 clock feature，用毫秒时间戳构造到期日期。
    let expiry = chrono::DateTime::from_timestamp_millis(expires_at).unwrap_or_default();
    params.not_after = rcgen::date_time_ymd(expiry.year(), expiry.month() as u8, expiry.day() as u8);

    let key_pair = KeyPair::generate()
        .map_err(|error| AppError::with_source(ErrorCode::InternalError, "无法生成证书私钥", error))?;
    let certificate = params.self_signed(&key_pair).map_err(|error| {
        AppError::with_source(ErrorCode::InternalError, "无法签发自签名证书", error)
    })?;
    let cert_pem = certificate.pem();
    let key_pem = key_pair.serialize_pem();
    let fingerprint = fingerprint(certificate.der().as_ref());
    let not_after = expiry.format("%Y-%m-%d").to_string();

    write_private(&dir.join(KEY_FILE_NAME), &key_pem)?;
    write_private(&dir.join(CERT_FILE_NAME), &cert_pem)?;
    let meta = CertMeta {
        fingerprint: fingerprint.clone(),
        not_after: not_after.clone(),
        expires_at,
    };
    write_private(
        &dir.join(META_FILE_NAME),
        &serde_json::to_string_pretty(&meta)
            .map_err(|error| AppError::with_source(ErrorCode::InternalError, "无法序列化证书元数据", error))?,
    )?;

    Ok(TlsMaterial {
        cert_pem,
        key_pem,
        fingerprint,
        not_after,
    })
}

/// 证书 DER 的 SHA-256，大写冒号分隔，便于用户核对。
fn fingerprint(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    digest
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn write_private(path: &Path, contents: &str) -> AppResult<()> {
    std::fs::write(path, contents).map_err(|error| {
        AppError::with_source(
            ErrorCode::InternalError,
            format!("无法写入证书文件：{}", path.display()),
            error,
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// rustls 0.23 需要显式安装 CryptoProvider；重复安装被忽略。
fn install_rustls_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn certificate_is_created_and_reused() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let server = RemoteServer::new(dir.path().to_path_buf());

        let first = server.ensure_certificate().expect("first certificate");
        let second = server.ensure_certificate().expect("second certificate");

        assert_eq!(first.fingerprint, second.fingerprint);
        assert!(dir.path().join(CERT_FILE_NAME).exists());
        assert!(dir.path().join(KEY_FILE_NAME).exists());
        assert!(dir.path().join(META_FILE_NAME).exists());
        assert!(!first.fingerprint.is_empty());
    }

    #[test]
    fn certificate_san_contains_loopback_and_hostname() {
        let sans = certificate_sans();
        assert!(sans.iter().any(|host| host == "localhost"));
        assert!(sans.iter().any(|host| host == "127.0.0.1"));
        if let Ok(name) = std::env::var("COMPUTERNAME") {
            let name = name.trim();
            if !name.is_empty() {
                assert!(
                    sans.iter().any(|host| host == name),
                    "SAN 应包含本机主机名 {name}"
                );
            }
        }
        if let Some(ip) = outbound_ipv4() {
            let text = ip.to_string();
            assert!(sans.iter().any(|host| host == &text), "SAN 应包含出口 IPv4 {text}");
        }
    }

    #[test]
    fn expired_or_corrupt_metadata_regenerates_certificate() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let server = RemoteServer::new(dir.path().to_path_buf());

        let first = server.ensure_certificate().expect("first certificate");
        std::fs::write(dir.path().join(META_FILE_NAME), "not-json").expect("corrupt meta");
        let second = server
            .ensure_certificate()
            .expect("rebuilt after corrupt meta");
        assert_ne!(first.fingerprint, second.fingerprint);

        let expired = CertMeta {
            fingerprint: second.fingerprint.clone(),
            not_after: second.not_after.clone(),
            expires_at: 0,
        };
        std::fs::write(
            dir.path().join(META_FILE_NAME),
            serde_json::to_string(&expired).expect("meta json"),
        )
        .expect("expired meta");
        let third = server.ensure_certificate().expect("rebuilt after expiry");
        assert_ne!(second.fingerprint, third.fingerprint);
    }

    #[test]
    fn certificate_rotates_inside_renew_window() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let server = RemoteServer::new(dir.path().to_path_buf());

        let first = server.ensure_certificate().expect("first certificate");
        let year: i32 = first.not_after[..4].parse().expect("not_after year");
        let current = chrono::DateTime::from_timestamp_millis(now_ms())
            .expect("now")
            .year();
        assert!(
            (year - (current + 10)).abs() <= 1,
            "证书有效期应约为 10 年：{}",
            first.not_after
        );

        // 到期前 10 天落在 30 天续期窗口内，应重建证书。
        let renewing = CertMeta {
            fingerprint: first.fingerprint.clone(),
            not_after: first.not_after.clone(),
            expires_at: now_ms() + 10 * 24 * 60 * 60 * 1000,
        };
        std::fs::write(
            dir.path().join(META_FILE_NAME),
            serde_json::to_string(&renewing).expect("meta json"),
        )
        .expect("renewing meta");
        let second = server.ensure_certificate().expect("rotated certificate");
        assert_ne!(
            first.fingerprint, second.fingerprint,
            "续期窗口内应重建证书"
        );
    }

    #[test]
    fn status_reports_stopped_by_default() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let server = RemoteServer::new(dir.path().to_path_buf());

        let status = server.status();
        assert!(!status.running);
        assert!(status.port.is_none());
        assert!(status.addresses.is_empty());
        assert!(status.fingerprint.is_none());
        assert!(status.error.is_none());
    }
}
