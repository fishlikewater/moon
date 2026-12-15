//! 运行活动注册表与持久化辅助。
//!
//! 内存注册表负责 `seq` 递增与运行期实时快照；持久化由 `RunActivityStore`
//! 在广播前完成，进程重启后运行详情仍可回看。旧活动按保留期清理。

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;

use crate::domain::now_ms;
use crate::domain::run::{RunActivity, RunActivityKind, RunActivityMeta};
use crate::error::AppResult;
use crate::store::RunActivityStore;

/// 单个运行保留的活动条数上限；超出时丢弃最旧条目。
pub const RUN_ACTIVITY_LIMIT: usize = 300;
/// 注册表最多保留的运行数。
pub const RUN_ACTIVITY_RUN_LIMIT: usize = 200;
/// 活动保留期：早于 30 天的活动由启动与周期清理删除。
pub const RUN_ACTIVITY_RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;

const RUN_ACTIVITY_TITLE_LIMIT: usize = 120;
/// ToolStart 单行摘要上限；工具结果全文直接存 `detail`，不经该摘要截断。
const TOOL_PAYLOAD_LIMIT: usize = 400;

const PREFERRED_INPUT_KEYS: [&str; 8] = [
    "command",
    "file_path",
    "path",
    "pattern",
    "query",
    "url",
    "description",
    "prompt",
];

#[derive(Default)]
struct RegistryState {
    activities: HashMap<i64, Vec<RunActivity>>,
    seq_by_run: HashMap<i64, i64>,
    order: VecDeque<i64>,
}

#[derive(Default)]
pub struct RunActivityRegistry {
    state: Mutex<RegistryState>,
}

impl RunActivityRegistry {
    /// 追加一条活动并返回落定快照；`seq` 在单个运行内严格递增。
    pub fn record(
        &self,
        run_id: i64,
        kind: RunActivityKind,
        title: &str,
        detail: Option<&str>,
        meta: RunActivityMeta,
    ) -> RunActivity {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let seq = state.seq_by_run.get(&run_id).copied().unwrap_or(0) + 1;
        state.seq_by_run.insert(run_id, seq);

        let trimmed = detail.unwrap_or("").trim();
        let activity = RunActivity {
            run_id,
            seq,
            kind,
            title: truncate(title, RUN_ACTIVITY_TITLE_LIMIT),
            detail: if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            },
            tool_call_id: clean_meta_text(meta.tool_call_id),
            tool_name: clean_meta_text(meta.tool_name),
            input: meta.input.as_ref().and_then(serialize_tool_input),
            ok: meta.ok,
            at: now_ms(),
        };

        if !state.activities.contains_key(&run_id) {
            state.order.push_back(run_id);
        }
        let list = state.activities.entry(run_id).or_default();
        list.push(activity.clone());
        if list.len() > RUN_ACTIVITY_LIMIT {
            let excess = list.len() - RUN_ACTIVITY_LIMIT;
            list.drain(0..excess);
        }

        while state.activities.len() > RUN_ACTIVITY_RUN_LIMIT {
            let Some(evicted) = state.order.pop_front() else {
                break;
            };
            state.activities.remove(&evicted);
            state.seq_by_run.remove(&evicted);
        }
        activity
    }

    /// 按 `seq` 升序返回某次运行的当前活动快照（副本）。
    pub fn list(&self, run_id: i64) -> Vec<RunActivity> {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .activities
            .get(&run_id)
            .cloned()
            .unwrap_or_default()
    }

    /// 已缓存的运行数量（测试与诊断用）。
    pub fn run_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .activities
            .len()
    }
}

/// 把数据库快照与内存快照按 `seq` 合并；内存值优先，运行中可读到最新条目。
pub fn merge_activities(
    persisted: Vec<RunActivity>,
    live: Vec<RunActivity>,
) -> Vec<RunActivity> {
    let mut by_seq: BTreeMap<i64, RunActivity> = persisted
        .into_iter()
        .map(|activity| (activity.seq, activity))
        .collect();
    for activity in live {
        by_seq.insert(activity.seq, activity);
    }
    let mut merged: Vec<RunActivity> = by_seq.into_values().collect();
    // 落库偶发失败时，持久化快照可能仍含内存已淘汰的旧条目；合并后按
    // 上限保留最新 seq，保证读取结果与「单次运行最多 300 条」一致。
    if merged.len() > RUN_ACTIVITY_LIMIT {
        let excess = merged.len() - RUN_ACTIVITY_LIMIT;
        merged.drain(0..excess);
    }
    merged
}

/// 删除早于保留期的活动；返回删除行数。
pub async fn prune_expired(store: &RunActivityStore) -> AppResult<u64> {
    store
        .prune_before(now_ms() - RUN_ACTIVITY_RETENTION_MS)
        .await
}

/// 生产启动循环：按固定周期清理过期活动，与调度循环共用首轮延迟语义。
pub fn spawn_prune_loop(store: RunActivityStore, period: Duration) {
    crate::services::task_scheduler::spawn_periodic(period, move || {
        let store = store.clone();
        async move {
            match prune_expired(&store).await {
                Ok(0) => {}
                Ok(deleted) => tracing::info!(deleted, "run activities pruned"),
                Err(error) => tracing::warn!(%error, "run activity prune failed"),
            }
        }
    });
}

/// 元数据文本去空白并按标题上限截断；空串归为 None，避免落空列。
fn clean_meta_text(value: Option<String>) -> Option<String> {
    let trimmed = value?.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(truncate(&trimmed, RUN_ACTIVITY_TITLE_LIMIT))
    }
}

/// 序列化工具输入；完整保留 JSON 文本，仅空值返回 None。
fn serialize_tool_input(value: &Value) -> Option<String> {
    if value.is_null() {
        return None;
    }
    serde_json::to_string(value).ok()
}

/// 把工具输入压缩成一行可读摘要（ToolStart 单行展示用，最多 400 字符）。
pub fn summarize_tool_payload(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(truncate(trimmed, TOOL_PAYLOAD_LIMIT))
            }
        }
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        Value::Object(map) => {
            for key in PREFERRED_INPUT_KEYS {
                if let Some(Value::String(candidate)) = map.get(key) {
                    let trimmed = candidate.trim();
                    if !trimmed.is_empty() {
                        return Some(truncate(trimmed, TOOL_PAYLOAD_LIMIT));
                    }
                }
            }
            let text = serde_json::to_string(value).ok()?;
            if text.is_empty() {
                None
            } else {
                Some(truncate(&text, TOOL_PAYLOAD_LIMIT))
            }
        }
        Value::Array(_) => {
            let text = serde_json::to_string(value).ok()?;
            if text.is_empty() {
                None
            } else {
                Some(truncate(&text, TOOL_PAYLOAD_LIMIT))
            }
        }
    }
}

/// 组织本轮用量文案；全部缺失时返回 None，避免产生空活动。
pub fn format_usage_summary(
    token_count: Option<i64>,
    tool_call_count: Option<i64>,
    duration_ms: Option<i64>,
) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(tokens) = token_count {
        parts.push(format!("tokens {tokens}"));
    }
    if let Some(tools) = tool_call_count {
        parts.push(format!("工具 {tools} 次"));
    }
    if let Some(duration) = duration_ms {
        parts.push(format!("{:.1}s", duration as f64 / 1000.0));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

pub fn truncate(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_string();
    }
    let mut truncated: String = text.chars().take(limit).collect();
    truncated.push('…');
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn summarizes_preferred_fields() {
        assert_eq!(
            summarize_tool_payload(&json!({ "command": "  cargo test  ", "path": "/x" })),
            Some("cargo test".to_string())
        );
        assert_eq!(
            summarize_tool_payload(&json!({ "other": 1 })),
            Some("{\"other\":1}".to_string())
        );
        assert_eq!(summarize_tool_payload(&Value::Null), None);
    }

    #[test]
    fn formats_usage() {
        assert_eq!(
            format_usage_summary(Some(120), Some(2), Some(1500)),
            Some("tokens 120 · 工具 2 次 · 1.5s".to_string())
        );
        assert_eq!(format_usage_summary(None, None, None), None);
    }

    #[test]
    fn activity_seq_and_limits() {
        let registry = RunActivityRegistry::default();
        let first = registry.record(
            1,
            RunActivityKind::Tool,
            "调用 shell",
            Some(" cargo "),
            RunActivityMeta::default(),
        );
        let second = registry.record(
            1,
            RunActivityKind::Reasoning,
            "思考",
            None,
            RunActivityMeta::default(),
        );
        assert_eq!(first.seq, 1);
        assert_eq!(first.detail.as_deref(), Some("cargo"));
        assert_eq!(second.seq, 2);
        assert_eq!(registry.list(1).len(), 2);
        assert_eq!(registry.list(2).len(), 0);
    }

    fn activity(seq: i64, title: &str) -> RunActivity {
        RunActivity {
            run_id: 1,
            seq,
            kind: RunActivityKind::Status,
            title: title.to_string(),
            detail: None,
            tool_call_id: None,
            tool_name: None,
            input: None,
            ok: None,
            at: seq * 10,
        }
    }

    #[test]
    fn records_tool_meta_and_preserves_full_input() {
        let registry = RunActivityRegistry::default();
        let start = registry.record(
            1,
            RunActivityKind::Tool,
            "调用 shell",
            Some("cargo test"),
            RunActivityMeta {
                tool_call_id: Some(" t1 ".to_string()),
                tool_name: Some("shell".to_string()),
                input: Some(json!({ "command": "cargo test" })),
                ok: None,
            },
        );
        assert_eq!(start.tool_call_id.as_deref(), Some("t1"));
        assert_eq!(start.tool_name.as_deref(), Some("shell"));
        assert_eq!(
            start.input.as_deref(),
            Some("{\"command\":\"cargo test\"}")
        );
        assert_eq!(start.ok, None);

        let end = registry.record(
            1,
            RunActivityKind::Tool,
            "shell 失败",
            Some("boom"),
            RunActivityMeta {
                tool_call_id: Some("t1".to_string()),
                ok: Some(false),
                ..RunActivityMeta::default()
            },
        );
        assert_eq!(end.tool_call_id.as_deref(), Some("t1"));
        assert_eq!(end.tool_name, None);
        assert_eq!(end.input, None);
        assert_eq!(end.ok, Some(false));

        // 结构化长输入：完整 JSON 落库，不经截断包装。
        let long_object = json!({
            "path": "notes.md",
            "content": format!("{}{}", "x".repeat(2500), "TAIL_OBJECT"),
        });
        let stored_object = registry.record(
            1,
            RunActivityKind::Tool,
            "调用 write",
            None,
            RunActivityMeta {
                input: Some(long_object.clone()),
                ..RunActivityMeta::default()
            },
        );
        let stored = stored_object
            .input
            .as_deref()
            .expect("完整输入必须落库");
        let parsed_object: Value =
            serde_json::from_str(stored).expect("完整输入必须是合法 JSON 对象");
        assert_eq!(parsed_object, long_object);

        // 非对象长输入（字符串）：仍作为完整 JSON 字符串保存。
        let long_input = format!("{}{}", "y".repeat(2500), "TAIL_TEXT");
        let stored_string = registry.record(
            1,
            RunActivityKind::Tool,
            "调用 shell",
            None,
            RunActivityMeta {
                input: Some(Value::String(long_input.clone())),
                ..RunActivityMeta::default()
            },
        );
        let stored = stored_string.input.as_deref().expect("长输入必须落库");
        let parsed: Value = serde_json::from_str(stored).expect("输入必须是合法 JSON");
        assert_eq!(parsed.as_str(), Some(long_input.as_str()));
        assert!(!stored.contains('…'), "完整输入不应附加截断标记");
    }

    #[test]
    fn record_preserves_full_detail_while_title_stays_bounded() {
        let registry = RunActivityRegistry::default();
        let long_detail = format!("{}{}", "d".repeat(1400), "TAIL_DETAIL");
        let activity = registry.record(
            1,
            RunActivityKind::Tool,
            &"长标题".repeat(80),
            Some(&long_detail),
            RunActivityMeta::default(),
        );
        assert_eq!(activity.detail.as_deref(), Some(long_detail.as_str()));
        assert_eq!(activity.title.chars().count(), RUN_ACTIVITY_TITLE_LIMIT + 1);
        assert!(activity.title.ends_with('…'));
    }

    #[test]
    fn summarize_tool_payload_keeps_compact_summary_limit() {
        let long_command = format!("{}{}", "c".repeat(TOOL_PAYLOAD_LIMIT + 30), "TAIL");
        let summary = summarize_tool_payload(&json!({ "command": long_command }))
            .expect("应生成摘要");
        assert_eq!(summary.chars().count(), TOOL_PAYLOAD_LIMIT + 1);
        assert!(summary.ends_with('…'));
    }

    #[test]
    fn drops_blank_meta_text() {
        let registry = RunActivityRegistry::default();
        let activity = registry.record(
            1,
            RunActivityKind::Tool,
            "调用工具",
            None,
            RunActivityMeta {
                tool_call_id: Some("   ".to_string()),
                tool_name: Some(String::new()),
                input: Some(Value::Null),
                ok: None,
            },
        );
        assert_eq!(activity.tool_call_id, None);
        assert_eq!(activity.tool_name, None);
        assert_eq!(activity.input, None);
    }

    #[test]
    fn merge_prefers_live_and_orders_by_seq() {
        let merged = merge_activities(
            vec![activity(2, "旧"), activity(1, "第一条")],
            vec![activity(2, "最新"), activity(3, "第三条")],
        );
        assert_eq!(
            merged.iter().map(|item| item.seq).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(merged[1].title, "最新");
    }

    /// 持久化落后一条时（如末条落库失败），合并不能把内存已淘汰的旧条目
    /// 带回来：读取仍须保留最新 300 条。
    #[test]
    fn merge_caps_to_latest_limit() {
        let limit = RUN_ACTIVITY_LIMIT as i64;
        let persisted: Vec<RunActivity> = (1..=limit).map(|seq| activity(seq, "持久")).collect();
        let live: Vec<RunActivity> = (2..=limit + 1).map(|seq| activity(seq, "内存")).collect();
        let merged = merge_activities(persisted, live);
        assert_eq!(merged.len(), RUN_ACTIVITY_LIMIT);
        assert_eq!(merged.first().unwrap().seq, 2);
        assert_eq!(merged.last().unwrap().seq, limit + 1);
        assert!(merged.iter().all(|item| item.title == "内存"));
    }
}
