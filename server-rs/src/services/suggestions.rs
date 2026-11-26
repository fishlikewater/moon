//! 建议下一提示：运行成功后用设置里选定的供应商模型生成一句提示。
//!
//! 设计约束：
//! - 建议只存在内存（`RwLock<HashMap<..>>`），进程重启即失效，不落库；
//! - 生成失败只记日志，不改变运行终态、不向用户报错；
//! - 供应商 API Key 只用于请求头，不写日志、不出现在错误文本里。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tokio::sync::RwLock;

use crate::domain::event::RoomEvent;
use crate::domain::message::{MessageKind, MessageSenderType, MessageStatus};
use crate::domain::provider::ProviderProtocol;
use crate::domain::suggestion::RoomSuggestion;
use crate::services::chat::BroadcastFn;
use crate::services::settings::SettingsService;
use crate::store::{ApiProviderStore, MessageStore, RoomStore};

/// 建议文本上限（字符）。
pub const SUGGESTION_MAX_CHARS: usize = 120;
/// 送入模型的对话转录上限（字符）。
pub const TRANSCRIPT_MAX_CHARS: usize = 4_000;
/// 最多取多少条历史回复参与转录。
const MAX_TRANSCRIPT_MESSAGES: usize = 10;
/// 单次模型请求超时。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// 生成建议使用的系统提示词。
const SYSTEM_PROMPT: &str = "你是 Moon 多智能体工作台的提示词助手。根据给定的房间对话，\
替用户写出一条接下来最可能发送的简短指令或问题。只输出这一条内容，\
不要解释、不要引号、不要编号，不超过 60 字。";

pub struct SuggestionService {
    settings: Arc<SettingsService>,
    providers: ApiProviderStore,
    messages: MessageStore,
    rooms: RoomStore,
    broadcast: BroadcastFn,
    hub: RwLock<HashMap<i64, RoomSuggestion>>,
    client: reqwest::Client,
}

impl SuggestionService {
    pub fn new(
        settings: Arc<SettingsService>,
        providers: ApiProviderStore,
        messages: MessageStore,
        rooms: RoomStore,
        broadcast: BroadcastFn,
    ) -> Self {
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            settings,
            providers,
            messages,
            rooms,
            broadcast,
            hub: RwLock::new(HashMap::new()),
            client,
        }
    }

    /// 房间当前建议；没有则 `None`。
    pub async fn current(&self, room_id: i64) -> Option<RoomSuggestion> {
        self.hub.read().await.get(&room_id).cloned()
    }

    /// 运行成功后的触发入口：任何失败都只记日志。
    pub async fn maybe_generate(&self, room_id: i64, run_id: i64) {
        match self.generate(room_id, run_id).await {
            Ok(Some(suggestion)) => {
                // 生成是并发 spawn 的：旧运行的建议可能晚于新运行返回，
                // 按 run_id 单调接受，避免旧建议覆盖新建议。
                let mut hub = self.hub.write().await;
                if hub
                    .get(&room_id)
                    .is_some_and(|existing| existing.run_id > suggestion.run_id)
                {
                    return;
                }
                hub.insert(room_id, suggestion.clone());
                drop(hub);
                (self.broadcast)(
                    room_id,
                    &RoomEvent::SuggestionUpdated {
                        room_id,
                        suggestion,
                    },
                );
            }
            // 关闭、供应商/模型缺失等正常跳过，不告警。
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(
                    event = "suggestion_generation_failed",
                    room_id,
                    run_id,
                    error = %error,
                    "suggestion generation skipped"
                );
            }
        }
    }

    async fn generate(&self, room_id: i64, run_id: i64) -> Result<Option<RoomSuggestion>, String> {
        let settings = self
            .settings
            .get()
            .await
            .map_err(|error| error.message)?
            .settings;
        if !settings.suggest_next_prompt_enabled {
            return Ok(None);
        }
        let provider = self
            .providers
            .get_by_id(settings.suggest_next_prompt_provider_id)
            .await
            .map_err(|error| error.message)?
            .ok_or_else(|| {
                format!(
                    "建议供应商不存在：{}",
                    settings.suggest_next_prompt_provider_id
                )
            })?;
        if !provider.enabled {
            return Ok(None);
        }
        let Some(model) = provider
            .models
            .iter()
            .find(|model| model.id == settings.suggest_next_prompt_model_id)
        else {
            return Err("建议模型不在供应商模型列表中".to_string());
        };

        let room_name = self
            .rooms
            .get_by_id(room_id)
            .await
            .map_err(|error| error.message)?
            .map(|room| room.name)
            .unwrap_or_else(|| format!("房间 #{room_id}"));
        let messages = self
            .messages
            .list_by_room(room_id)
            .await
            .map_err(|error| error.message)?;
        let entries: Vec<(String, String)> = messages
            .iter()
            .filter(|message| {
                message.kind == MessageKind::Reply
                    && message.status == MessageStatus::Final
                    && !message.content.trim().is_empty()
            })
            .map(|message| {
                let speaker = match message.sender_type {
                    MessageSenderType::User => "用户",
                    MessageSenderType::Agent => "助手",
                    MessageSenderType::System => "系统",
                };
                (speaker.to_string(), message.content.clone())
            })
            .collect();
        let transcript = build_transcript(&entries);
        if transcript.is_empty() {
            return Ok(None);
        }

        let user_prompt = format!(
            "房间：{room_name}\n最近对话：\n{transcript}\n\n请写出用户接下来最可能发送的一条提示。"
        );
        let body = completion_body(provider.protocol, &model.id, SYSTEM_PROMPT, &user_prompt);
        let payload = serde_json::to_vec(&body)
            .map_err(|error| format!("请求序列化失败：{error}"))?;
        let endpoint = completion_endpoint(provider.protocol, &provider.base_url);
        let api_key = provider.api_key.trim();
        let mut request = self
            .client
            .post(&endpoint)
            .header("content-type", "application/json")
            .body(payload);
        request = match provider.protocol {
            ProviderProtocol::Openai => {
                if api_key.is_empty() {
                    request
                } else {
                    request.bearer_auth(api_key)
                }
            }
            ProviderProtocol::Anthropic => {
                let request = request.header("anthropic-version", "2023-06-01");
                if api_key.is_empty() {
                    request
                } else {
                    request.header("x-api-key", api_key)
                }
            }
        };

        let response = request
            .send()
            .await
            .map_err(|error| format!("请求供应商失败：{error}"))?;
        let status = response.status();
        let raw = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "供应商返回 HTTP {}：{}",
                status.as_u16(),
                truncate(&raw, 300)
            ));
        }
        let value = parse_completion_body(&raw)?;
        let text =
            parse_completion(provider.protocol, &value).ok_or_else(|| "响应中没有文本".to_string())?;
        Ok(normalize_suggestion(&text).map(|text| RoomSuggestion {
            room_id,
            run_id,
            text,
            created_at: now_ms(),
        }))
    }
}

/// 请求路径：base 已含 `/v1` 时不重复拼接。
pub fn completion_endpoint(protocol: ProviderProtocol, base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let has_v1 = base.ends_with("/v1");
    match protocol {
        ProviderProtocol::Openai => {
            if has_v1 {
                format!("{base}/chat/completions")
            } else {
                format!("{base}/v1/chat/completions")
            }
        }
        ProviderProtocol::Anthropic => {
            if has_v1 {
                format!("{base}/messages")
            } else {
                format!("{base}/v1/messages")
            }
        }
    }
}

/// 两种协议的请求体形状。
pub fn completion_body(
    protocol: ProviderProtocol,
    model: &str,
    system: &str,
    user: &str,
) -> Value {
    match protocol {
        ProviderProtocol::Openai => json!({
            "model": model,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": user },
            ],
            "max_tokens": 200,
            "temperature": 0.4,
        }),
        ProviderProtocol::Anthropic => json!({
            "model": model,
            "system": system,
            "messages": [{ "role": "user", "content": user }],
            "max_tokens": 200,
            "temperature": 0.4,
        }),
    }
}

/// 解析 2xx 响应体中的首个 JSON 值。
///
/// 部分 OpenAI 兼容 relay 会在非流式 JSON 后追加 `data: [DONE]`，
/// 严格解析整段正文会因尾随内容失败；这里只读取首个完整 JSON 值，
/// 首个值之前就是非法内容时仍返回解析错误。
fn parse_completion_body(raw: &str) -> Result<Value, String> {
    serde_json::Deserializer::from_str(raw)
        .into_iter::<Value>()
        .next()
        .transpose()
        .map_err(|error| format!("响应解析失败：{error}"))?
        .ok_or_else(|| "响应解析失败：响应体为空".to_string())
}

/// 从响应体里取出第一条文本。
pub fn parse_completion(protocol: ProviderProtocol, value: &Value) -> Option<String> {
    match protocol {
        ProviderProtocol::Openai => value["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_string),
        ProviderProtocol::Anthropic => value["content"]
            .as_array()?
            .iter()
            .find(|block| block["type"].as_str() == Some("text"))
            .and_then(|block| block["text"].as_str())
            .map(str::to_string),
    }
}

/// 折叠空白并截断到上限；空文本返回 `None`。
pub fn normalize_suggestion(raw: &str) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let text: String = collapsed.chars().take(SUGGESTION_MAX_CHARS).collect();
    let text = text.trim_end().to_string();
    (!text.is_empty()).then_some(text)
}

/// 从尾部累计最近对话，超预算时保留最后一条的尾部。
pub fn build_transcript(entries: &[(String, String)]) -> String {
    let mut picked: Vec<String> = Vec::new();
    let mut used = 0usize;
    for (speaker, content) in entries.iter().rev().take(MAX_TRANSCRIPT_MESSAGES) {
        let line = format!("{speaker}：{}", content.trim());
        let len = line.chars().count();
        if used + len > TRANSCRIPT_MAX_CHARS {
            if picked.is_empty() {
                let skipped = len.saturating_sub(TRANSCRIPT_MAX_CHARS);
                picked.push(line.chars().skip(skipped).collect());
            }
            break;
        }
        used += len;
        picked.push(line);
    }
    picked.reverse();
    picked.join("\n")
}

fn truncate(raw: &str, max_chars: usize) -> String {
    raw.chars().take(max_chars).collect()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_join_v1_once() {
        assert_eq!(
            completion_endpoint(ProviderProtocol::Openai, "https://relay.example/v1"),
            "https://relay.example/v1/chat/completions"
        );
        assert_eq!(
            completion_endpoint(ProviderProtocol::Openai, "https://relay.example/"),
            "https://relay.example/v1/chat/completions"
        );
        assert_eq!(
            completion_endpoint(ProviderProtocol::Anthropic, "https://api.deepseek.com/anthropic"),
            "https://api.deepseek.com/anthropic/v1/messages"
        );
        assert_eq!(
            completion_endpoint(ProviderProtocol::Anthropic, "https://relay.example/v1/"),
            "https://relay.example/v1/messages"
        );
    }

    #[test]
    fn bodies_match_protocol_shapes() {
        let openai = completion_body(ProviderProtocol::Openai, "m1", "SYS", "USER");
        assert_eq!(openai["model"], "m1");
        assert_eq!(openai["messages"][0]["role"], "system");
        assert_eq!(openai["messages"][1]["content"], "USER");
        assert!(openai.get("system").is_none());

        let anthropic = completion_body(ProviderProtocol::Anthropic, "m1", "SYS", "USER");
        assert_eq!(anthropic["model"], "m1");
        assert_eq!(anthropic["system"], "SYS");
        assert_eq!(anthropic["messages"][0]["role"], "user");
        assert!(anthropic["messages"][0].get("system").is_none());
    }

    #[test]
    fn parses_both_protocol_responses() {
        let openai = json!({
            "choices": [{ "message": { "content": "继续检查测试覆盖率" } }]
        });
        assert_eq!(
            parse_completion(ProviderProtocol::Openai, &openai).as_deref(),
            Some("继续检查测试覆盖率")
        );
        let anthropic = json!({
            "content": [
                { "type": "thinking", "text": "忽略" },
                { "type": "text", "text": "补充一条回归测试" }
            ]
        });
        assert_eq!(
            parse_completion(ProviderProtocol::Anthropic, &anthropic).as_deref(),
            Some("补充一条回归测试")
        );
        assert_eq!(parse_completion(ProviderProtocol::Openai, &json!({})), None);
        assert_eq!(
            parse_completion(ProviderProtocol::Anthropic, &json!({ "content": [] })),
            None
        );
    }

    #[test]
    fn parses_first_json_value_with_trailing_sse_terminator() {
        let raw = r#"{"choices":[{"message":{"content":"继续补充测试"}}]}data: [DONE]"#;
        let value = parse_completion_body(raw).expect("应忽略尾随终止符");
        assert_eq!(
            parse_completion(ProviderProtocol::Openai, &value).as_deref(),
            Some("继续补充测试")
        );

        assert!(
            parse_completion_body(r#"{"choices":[]}"#)
                .expect("纯 JSON 仍应解析")
                .get("choices")
                .is_some()
        );
        assert!(parse_completion_body("not json at all").is_err());
        assert!(parse_completion_body(r#"xx{"choices":[]}"#).is_err());
        assert!(parse_completion_body("").is_err());
    }

    #[test]
    fn normalizes_and_caps_suggestion() {
        assert_eq!(
            normalize_suggestion("  继续\n\n  完善   文档  ").as_deref(),
            Some("继续 完善 文档")
        );
        assert_eq!(normalize_suggestion("   \n "), None);
        let long = "字".repeat(SUGGESTION_MAX_CHARS + 50);
        let trimmed = normalize_suggestion(&long).unwrap();
        assert_eq!(trimmed.chars().count(), SUGGESTION_MAX_CHARS);
    }

    #[test]
    fn transcript_keeps_recent_tail_within_budget() {
        let entries: Vec<(String, String)> = (0..20)
            .map(|index| ("用户".to_string(), format!("第 {index} 条消息")))
            .collect();
        let transcript = build_transcript(&entries);
        assert!(transcript.contains("第 19 条消息"));
        assert!(!transcript.contains("第 0 条消息"));
        assert_eq!(transcript.lines().count(), MAX_TRANSCRIPT_MESSAGES);

        // 单条超长：保留尾部且不切坏多字节字符。
        let huge = ("用户".to_string(), "汉".repeat(TRANSCRIPT_MAX_CHARS + 100));
        let tail = build_transcript(&[huge]);
        assert_eq!(tail.chars().count(), TRANSCRIPT_MAX_CHARS);
        assert!(tail.starts_with('汉'));
    }
}
