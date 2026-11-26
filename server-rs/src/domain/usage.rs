//! 用量与成本：模型单价、运行用量汇总。
//!
//! 金额统一为整数 micros（1 USD = 1,000,000 micros），避免浮点存储；
//! 单价语义是「每百万 token 的美元 micros」。

use serde::Serialize;

/// 模型单价；键为模型 id，跨供应商共用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPrice {
    pub model_id: String,
    pub price_per_million_micros: i64,
    pub updated_at: i64,
}

/// 时间范围内的总量。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTotals {
    /// 范围内全部运行数（含未上报用量的运行）。
    pub runs: i64,
    /// 上报过 token 的运行数。
    pub runs_with_usage: i64,
    pub tokens: i64,
    /// 按运行创建时快照单价估算的成本，micros。
    pub cost_micros: i64,
    /// 有用量但没有单价快照的运行数。
    pub unpriced_runs: i64,
}

/// 按模型/智能体/房间分组的一行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageGroup {
    /// 分组键；模型为空时是空串，智能体/房间为 id 字符串。
    pub key: String,
    pub label: String,
    pub runs: i64,
    pub tokens: i64,
    pub cost_micros: i64,
    pub unpriced_runs: i64,
}

/// 按本地日期分组的一行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageDay {
    /// `YYYY-MM-DD`。
    pub day: String,
    pub runs: i64,
    pub tokens: i64,
    pub cost_micros: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    pub from: i64,
    pub to: i64,
    pub totals: UsageTotals,
    pub by_model: Vec<UsageGroup>,
    pub by_agent: Vec<UsageGroup>,
    pub by_room: Vec<UsageGroup>,
    pub by_day: Vec<UsageDay>,
}
