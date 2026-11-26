//! 用量成本：时间范围校验、运行用量聚合与模型单价校验。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::domain::usage::{ModelPrice, UsageDay, UsageGroup, UsageSummary, UsageTotals};
use crate::error::{AppError, AppResult};
use crate::store::ModelPriceStore;

const DEFAULT_RANGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const MODEL_ID_MAX_CHARS: usize = 128;
const PRICE_MAX_MICROS: i64 = 1_000_000_000_000;

#[derive(Debug, Clone)]
pub struct UsageService {
    db: Db,
    prices: ModelPriceStore,
}

impl UsageService {
    pub fn new(db: Db, prices: ModelPriceStore) -> Self {
        Self { db, prices }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// 时间范围：缺省最近 30 天；`from` 晚于 `to` 视为非法。
    pub fn resolve_range(from: Option<i64>, to: Option<i64>) -> AppResult<(i64, i64)> {
        let to = to.unwrap_or_else(now_ms);
        let from = from.unwrap_or(to.saturating_sub(DEFAULT_RANGE_MS));
        if from > to {
            return Err(AppError::validation("from 不能晚于 to"));
        }
        Ok((from, to))
    }

    pub async fn summary(&self, from: Option<i64>, to: Option<i64>) -> AppResult<UsageSummary> {
        let (from, to) = Self::resolve_range(from, to)?;
        let totals = self.totals(from, to).await?;
        Ok(UsageSummary {
            from,
            to,
            totals,
            by_model: self.by_model(from, to).await?,
            by_agent: self.by_agent(from, to).await?,
            by_room: self.by_room(from, to).await?,
            by_day: self.by_day(from, to).await?,
        })
    }

    pub async fn list_prices(&self) -> AppResult<Vec<ModelPrice>> {
        self.prices.list().await
    }

    pub async fn upsert_price(
        &self,
        model_id: &str,
        price_per_million_micros: i64,
    ) -> AppResult<ModelPrice> {
        let model_id = Self::normalize_model_id(model_id)?;
        if !(1..=PRICE_MAX_MICROS).contains(&price_per_million_micros) {
            return Err(AppError::validation(
                "单价必须是 1–1,000,000,000,000 之间的整数 micros",
            ));
        }
        self.prices
            .upsert(model_id, price_per_million_micros)
            .await
    }

    pub async fn delete_price(&self, model_id: &str) -> AppResult<()> {
        let model_id = Self::normalize_model_id(model_id)?;
        self.prices.delete(model_id).await
    }

    fn normalize_model_id(model_id: &str) -> AppResult<&str> {
        let model_id = model_id.trim();
        if model_id.is_empty() || model_id.chars().count() > MODEL_ID_MAX_CHARS {
            return Err(AppError::validation(format!(
                "模型 id 必须是 1–{MODEL_ID_MAX_CHARS} 个字符"
            )));
        }
        Ok(model_id)
    }

    async fn totals(&self, from: i64, to: i64) -> AppResult<UsageTotals> {
        let row = sqlx::query_as::<_, TotalsRow>(
            "SELECT COUNT(*) AS runs,
                    COALESCE(SUM(CASE WHEN token_count IS NOT NULL THEN 1 ELSE 0 END), 0)
                        AS runs_with_usage,
                    COALESCE(SUM(token_count), 0) AS tokens,
                    COALESCE(SUM(CASE
                        WHEN token_count IS NOT NULL AND model_price_micros IS NOT NULL
                        THEN (token_count * model_price_micros + 500000) / 1000000
                        ELSE 0 END), 0) AS cost_micros,
                    COALESCE(SUM(CASE
                        WHEN token_count IS NOT NULL AND model_price_micros IS NULL
                        THEN 1 ELSE 0 END), 0) AS unpriced_runs
               FROM agent_runs
              WHERE created_at >= ? AND created_at <= ?",
        )
        .bind(from)
        .bind(to)
        .fetch_one(self.pool())
        .await?;
        Ok(UsageTotals {
            runs: row.runs,
            runs_with_usage: row.runs_with_usage,
            tokens: row.tokens,
            cost_micros: row.cost_micros,
            unpriced_runs: row.unpriced_runs,
        })
    }

    async fn by_model(&self, from: i64, to: i64) -> AppResult<Vec<UsageGroup>> {
        let rows = sqlx::query_as::<_, ModelGroupRow>(
            "SELECT COALESCE(model_id, '') AS key,
                    COUNT(*) AS runs,
                    COALESCE(SUM(token_count), 0) AS tokens,
                    COALESCE(SUM(CASE
                        WHEN token_count IS NOT NULL AND model_price_micros IS NOT NULL
                        THEN (token_count * model_price_micros + 500000) / 1000000
                        ELSE 0 END), 0) AS cost_micros,
                    COALESCE(SUM(CASE
                        WHEN token_count IS NOT NULL AND model_price_micros IS NULL
                        THEN 1 ELSE 0 END), 0) AS unpriced_runs
               FROM agent_runs
              WHERE created_at >= ? AND created_at <= ?
              GROUP BY COALESCE(model_id, '')
              ORDER BY cost_micros DESC, key ASC",
        )
        .bind(from)
        .bind(to)
        .fetch_all(self.pool())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| UsageGroup {
                label: if row.key.is_empty() {
                    "未记录模型".to_string()
                } else {
                    row.key.clone()
                },
                key: row.key,
                runs: row.runs,
                tokens: row.tokens,
                cost_micros: row.cost_micros,
                unpriced_runs: row.unpriced_runs,
            })
            .collect())
    }

    async fn by_agent(&self, from: i64, to: i64) -> AppResult<Vec<UsageGroup>> {
        let rows = sqlx::query_as::<_, NamedGroupRow>(
            "SELECT CAST(r.agent_id AS TEXT) AS key,
                    COALESCE(MAX(a.name), '已删除智能体') AS label,
                    COUNT(*) AS runs,
                    COALESCE(SUM(r.token_count), 0) AS tokens,
                    COALESCE(SUM(CASE
                        WHEN r.token_count IS NOT NULL AND r.model_price_micros IS NOT NULL
                        THEN (r.token_count * r.model_price_micros + 500000) / 1000000
                        ELSE 0 END), 0) AS cost_micros,
                    COALESCE(SUM(CASE
                        WHEN r.token_count IS NOT NULL AND r.model_price_micros IS NULL
                        THEN 1 ELSE 0 END), 0) AS unpriced_runs
               FROM agent_runs r
               LEFT JOIN agents a ON a.id = r.agent_id
              WHERE r.created_at >= ? AND r.created_at <= ?
              GROUP BY r.agent_id
              ORDER BY cost_micros DESC, key ASC",
        )
        .bind(from)
        .bind(to)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn by_room(&self, from: i64, to: i64) -> AppResult<Vec<UsageGroup>> {
        let rows = sqlx::query_as::<_, NamedGroupRow>(
            "SELECT CAST(r.room_id AS TEXT) AS key,
                    COALESCE(MAX(rm.name), '已删除房间') AS label,
                    COUNT(*) AS runs,
                    COALESCE(SUM(r.token_count), 0) AS tokens,
                    COALESCE(SUM(CASE
                        WHEN r.token_count IS NOT NULL AND r.model_price_micros IS NOT NULL
                        THEN (r.token_count * r.model_price_micros + 500000) / 1000000
                        ELSE 0 END), 0) AS cost_micros,
                    COALESCE(SUM(CASE
                        WHEN r.token_count IS NOT NULL AND r.model_price_micros IS NULL
                        THEN 1 ELSE 0 END), 0) AS unpriced_runs
               FROM agent_runs r
               LEFT JOIN rooms rm ON rm.id = r.room_id
              WHERE r.created_at >= ? AND r.created_at <= ?
              GROUP BY r.room_id
              ORDER BY cost_micros DESC, key ASC",
        )
        .bind(from)
        .bind(to)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn by_day(&self, from: i64, to: i64) -> AppResult<Vec<UsageDay>> {
        let rows = sqlx::query_as::<_, DayRow>(
            "SELECT date(created_at / 1000, 'unixepoch', 'localtime') AS day,
                    COUNT(*) AS runs,
                    COALESCE(SUM(token_count), 0) AS tokens,
                    COALESCE(SUM(CASE
                        WHEN token_count IS NOT NULL AND model_price_micros IS NOT NULL
                        THEN (token_count * model_price_micros + 500000) / 1000000
                        ELSE 0 END), 0) AS cost_micros
               FROM agent_runs
              WHERE created_at >= ? AND created_at <= ?
              GROUP BY day
              ORDER BY day ASC",
        )
        .bind(from)
        .bind(to)
        .fetch_all(self.pool())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| UsageDay {
                day: row.day,
                runs: row.runs,
                tokens: row.tokens,
                cost_micros: row.cost_micros,
            })
            .collect())
    }
}

#[derive(sqlx::FromRow)]
struct TotalsRow {
    runs: i64,
    runs_with_usage: i64,
    tokens: i64,
    cost_micros: i64,
    unpriced_runs: i64,
}

#[derive(sqlx::FromRow)]
struct ModelGroupRow {
    key: String,
    runs: i64,
    tokens: i64,
    cost_micros: i64,
    unpriced_runs: i64,
}

#[derive(sqlx::FromRow)]
struct NamedGroupRow {
    key: String,
    label: String,
    runs: i64,
    tokens: i64,
    cost_micros: i64,
    unpriced_runs: i64,
}

impl From<NamedGroupRow> for UsageGroup {
    fn from(row: NamedGroupRow) -> Self {
        Self {
            key: row.key,
            label: row.label,
            runs: row.runs,
            tokens: row.tokens,
            cost_micros: row.cost_micros,
            unpriced_runs: row.unpriced_runs,
        }
    }
}

#[derive(sqlx::FromRow)]
struct DayRow {
    day: String,
    runs: i64,
    tokens: i64,
    cost_micros: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_defaults_to_last_30_days() {
        let (from, to) = UsageService::resolve_range(None, Some(1_000_000)).unwrap();
        assert_eq!(to, 1_000_000);
        assert_eq!(from, 1_000_000 - DEFAULT_RANGE_MS);
    }

    #[test]
    fn range_rejects_inverted_bounds() {
        assert!(UsageService::resolve_range(Some(2), Some(1)).is_err());
        assert!(UsageService::resolve_range(Some(1), Some(1)).is_ok());
    }
}
