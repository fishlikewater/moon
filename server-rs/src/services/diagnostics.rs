//! 本地诊断聚合：进程元信息、数据库大小与各表计数。

use std::path::PathBuf;
use std::time::Instant;

use serde::Serialize;

use crate::db::Db;
use crate::domain::now_ms;
use crate::error::AppResult;
use crate::services::remote_server::RemoteServerStatus;
use crate::store::diagnostics::{DiagnosticsCounts, DiagnosticsStore};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsResponse {
    pub version: String,
    pub started_at: i64,
    pub uptime_ms: i64,
    pub storage_root: String,
    /// 文件数据库路径；内存库为 null。
    pub db_path: Option<String>,
    /// 数据库主文件字节数；内存库或读取失败为 0。
    pub db_bytes: u64,
    pub schema_version: i64,
    pub counts: DiagnosticsCounts,
    /// 当前装配不提供远程监听时为 null。
    pub remote_server: Option<RemoteServerStatus>,
}

#[derive(Debug, Clone)]
pub struct DiagnosticsService {
    store: DiagnosticsStore,
    storage_root: PathBuf,
    started_at: i64,
    started: Instant,
}

impl DiagnosticsService {
    pub fn new(db: Db, storage_root: impl Into<PathBuf>) -> Self {
        Self {
            store: DiagnosticsStore::new(db),
            storage_root: storage_root.into(),
            started_at: now_ms(),
            started: Instant::now(),
        }
    }

    pub async fn snapshot(
        &self,
        remote_server: Option<RemoteServerStatus>,
    ) -> AppResult<DiagnosticsResponse> {
        let counts = self.store.counts().await?;
        let db = self.store.db();
        let db_path = db.path().map(|path| path.to_string_lossy().into_owned());
        let db_bytes = db
            .path()
            .and_then(|path| std::fs::metadata(path).ok())
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        Ok(DiagnosticsResponse {
            version: env!("CARGO_PKG_VERSION").to_string(),
            started_at: self.started_at,
            uptime_ms: self.started.elapsed().as_millis() as i64,
            storage_root: self.storage_root.to_string_lossy().into_owned(),
            db_path,
            db_bytes,
            schema_version: db.user_version().await?,
            counts,
            remote_server,
        })
    }
}
