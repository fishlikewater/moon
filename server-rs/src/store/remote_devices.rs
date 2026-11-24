//! 远程访问设备访问层。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::domain::remote::{RemoteDevice, RemoteScope};
use crate::error::{AppError, AppResult};

const DEVICE_COLUMNS: &str = "id, name, scope, created_at, last_seen_at, revoked_at";

#[derive(Debug, Clone)]
pub struct RemoteDeviceStore {
    db: Db,
}

impl RemoteDeviceStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// 记录一台已配对设备；令牌本身由调用方持有，这里只收哈希。
    pub async fn create(
        &self,
        name: &str,
        scope: RemoteScope,
        token_hash: &str,
    ) -> AppResult<RemoteDevice> {
        let created_at = now_ms();
        let result = sqlx::query(
            "INSERT INTO remote_devices (name, token_hash, scope, created_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(name)
        .bind(token_hash)
        .bind(scope.as_str())
        .bind(created_at)
        .execute(self.pool())
        .await?;

        Ok(RemoteDevice {
            id: result.last_insert_rowid(),
            name: name.to_string(),
            scope,
            created_at,
            last_seen_at: None,
            revoked_at: None,
        })
    }

    /// 按令牌哈希查活跃设备；已撤销设备不返回。
    pub async fn find_active_by_hash(&self, token_hash: &str) -> AppResult<Option<RemoteDevice>> {
        let row = sqlx::query_as::<_, DeviceRow>(&format!(
            "SELECT {DEVICE_COLUMNS} FROM remote_devices
              WHERE token_hash = ? AND revoked_at IS NULL"
        ))
        .bind(token_hash)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_device_row).transpose()
    }

    pub async fn list_active(&self) -> AppResult<Vec<RemoteDevice>> {
        let rows = sqlx::query_as::<_, DeviceRow>(&format!(
            "SELECT {DEVICE_COLUMNS} FROM remote_devices
              WHERE revoked_at IS NULL
              ORDER BY id"
        ))
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_device_row).collect()
    }

    pub async fn get_by_id(&self, id: i64) -> AppResult<Option<RemoteDevice>> {
        let row = sqlx::query_as::<_, DeviceRow>(&format!(
            "SELECT {DEVICE_COLUMNS} FROM remote_devices WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_device_row).transpose()
    }

    /// 更新最近访问时间；设备已被撤销时静默无效果。
    pub async fn touch_last_seen(&self, id: i64) -> AppResult<()> {
        sqlx::query(
            "UPDATE remote_devices SET last_seen_at = ?
              WHERE id = ? AND revoked_at IS NULL",
        )
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// 撤销设备；返回是否真的由活跃变为撤销。
    pub async fn revoke(&self, id: i64) -> AppResult<bool> {
        let result = sqlx::query(
            "UPDATE remote_devices SET revoked_at = ?
              WHERE id = ? AND revoked_at IS NULL",
        )
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

#[derive(sqlx::FromRow)]
struct DeviceRow {
    id: i64,
    name: String,
    scope: String,
    created_at: i64,
    last_seen_at: Option<i64>,
    revoked_at: Option<i64>,
}

fn map_device_row(row: DeviceRow) -> AppResult<RemoteDevice> {
    let scope = RemoteScope::parse(&row.scope)
        .ok_or_else(|| AppError::internal(format!("remote_devices.scope 非法：{}", row.scope)))?;
    Ok(RemoteDevice {
        id: row.id,
        name: row.name,
        scope,
        created_at: row.created_at,
        last_seen_at: row.last_seen_at,
        revoked_at: row.revoked_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn store() -> RemoteDeviceStore {
        let db = Db::open_in_memory().await.expect("in-memory db");
        RemoteDeviceStore::new(db)
    }

    #[tokio::test]
    async fn create_and_list_active() {
        let store = store().await;
        let created = store
            .create("客厅平板", RemoteScope::ReadOnly, "hash-a")
            .await
            .expect("create");
        assert_eq!(created.scope, RemoteScope::ReadOnly);
        assert!(created.last_seen_at.is_none());

        let listed = store.list_active().await.expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "客厅平板");
    }

    #[tokio::test]
    async fn find_active_by_hash_ignores_revoked() {
        let store = store().await;
        let created = store
            .create("手机", RemoteScope::Operable, "hash-b")
            .await
            .expect("create");
        assert!(store
            .find_active_by_hash("hash-b")
            .await
            .expect("find")
            .is_some());

        assert!(store.revoke(created.id).await.expect("revoke"));
        assert!(store
            .find_active_by_hash("hash-b")
            .await
            .expect("find")
            .is_none());
        assert!(store.list_active().await.expect("list").is_empty());
    }

    #[tokio::test]
    async fn revoke_is_idempotent() {
        let store = store().await;
        let created = store
            .create("平板", RemoteScope::Full, "hash-c")
            .await
            .expect("create");
        assert!(store.revoke(created.id).await.expect("first revoke"));
        assert!(!store.revoke(created.id).await.expect("second revoke"));
        assert!(store.get_by_id(created.id).await.expect("get").is_some());
    }
}
