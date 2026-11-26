//! 模型单价访问层：按模型 id 读写每百万 token 的美元 micros。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::domain::usage::ModelPrice;
use crate::error::AppResult;

const PRICE_COLUMNS: &str = "model_id, price_per_million_micros, updated_at";

#[derive(Debug, Clone)]
pub struct ModelPriceStore {
    db: Db,
}

impl ModelPriceStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    pub async fn get(&self, model_id: &str) -> AppResult<Option<ModelPrice>> {
        let row = sqlx::query_as::<_, PriceRow>(&format!(
            "SELECT {PRICE_COLUMNS} FROM model_prices WHERE model_id = ?"
        ))
        .bind(model_id)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(Into::into))
    }

    /// 按模型 id 排序，便于前端稳定渲染。
    pub async fn list(&self) -> AppResult<Vec<ModelPrice>> {
        let rows = sqlx::query_as::<_, PriceRow>(&format!(
            "SELECT {PRICE_COLUMNS} FROM model_prices ORDER BY model_id"
        ))
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// 插入或覆盖单价；`updated_at` 每次刷新。
    pub async fn upsert(&self, model_id: &str, price_per_million_micros: i64) -> AppResult<ModelPrice> {
        let updated_at = now_ms();
        sqlx::query(
            "INSERT INTO model_prices (model_id, price_per_million_micros, updated_at)
             VALUES (?, ?, ?)
             ON CONFLICT(model_id) DO UPDATE SET
               price_per_million_micros = excluded.price_per_million_micros,
               updated_at = excluded.updated_at",
        )
        .bind(model_id)
        .bind(price_per_million_micros)
        .bind(updated_at)
        .execute(self.pool())
        .await?;
        Ok(ModelPrice {
            model_id: model_id.to_string(),
            price_per_million_micros,
            updated_at,
        })
    }

    /// 删除幂等：不存在也返回成功。
    pub async fn delete(&self, model_id: &str) -> AppResult<()> {
        sqlx::query("DELETE FROM model_prices WHERE model_id = ?")
            .bind(model_id)
            .execute(self.pool())
            .await?;
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct PriceRow {
    model_id: String,
    price_per_million_micros: i64,
    updated_at: i64,
}

impl From<PriceRow> for ModelPrice {
    fn from(row: PriceRow) -> Self {
        Self {
            model_id: row.model_id,
            price_per_million_micros: row.price_per_million_micros,
            updated_at: row.updated_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn store() -> ModelPriceStore {
        let db = Db::open_in_memory().await.expect("in-memory db");
        ModelPriceStore::new(db)
    }

    #[tokio::test]
    async fn upsert_get_list_and_delete() {
        let store = store().await;
        assert_eq!(store.get("m1").await.expect("get"), None);

        let created = store.upsert("m1", 150_000).await.expect("upsert");
        assert_eq!(created.price_per_million_micros, 150_000);
        assert_eq!(store.get("m1").await.expect("get"), Some(created.clone()));

        let updated = store.upsert("m1", 250_000).await.expect("update");
        assert_eq!(updated.price_per_million_micros, 250_000);
        assert_eq!(store.list().await.expect("list"), vec![updated]);

        store.upsert("a0", 1).await.expect("second model");
        let listed = store.list().await.expect("list sorted");
        assert_eq!(
            listed.iter().map(|price| price.model_id.as_str()).collect::<Vec<_>>(),
            vec!["a0", "m1"]
        );

        store.delete("m1").await.expect("delete");
        assert_eq!(store.get("m1").await.expect("get gone"), None);
        store.delete("m1").await.expect("delete idempotent");
    }
}

