//! 模型目录 API 与 zcode 运行期模型覆盖。


use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use crate::common::{get, post, setup};
use moon_server::adapters::zcode_config::{
    create_zcode_model_override, ZcodeModelSelection,
};
use moon_server::domain::provider::{ApiProvider, ProviderModel, ProviderProtocol};
use serde_json::{json, Value};

struct EnvRestore {
    values: Vec<(String, Option<String>)>,
    _guard: crate::common::EnvLockGuard,
}

impl EnvRestore {
    fn save(keys: &[&str]) -> Self {
        let guard = crate::common::env_lock();
        let values = keys
            .iter()
            .map(|key| ((*key).to_string(), std::env::var(key).ok()))
            .collect();
        Self { values, _guard: guard }
    }

    fn set(&self, key: &str, value: &Path) {
        std::env::set_var(key, value);
    }
}

impl Drop for EnvRestore {
    fn drop(&mut self) {
        for (key, value) in &self.values {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

fn write_json(path: &Path, value: &Value) {
    // serde_json 只产生 UTF-8 字节；显式按字节写入，避免依赖平台默认编码。
    std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

fn write_text(path: &Path, text: &str) {
    std::fs::write(path, text.as_bytes()).unwrap();
}

fn sample_zcode_config() -> Value {
    json!({
        "schemaVersion": 1,
        "config": {
            "providerOrder": ["prov-a"],
            "providerConfigRules": {
                "providerRules": [
                    {
                        "providerId": "prov-a",
                        "providerName": "Alpha",
                        "config": {
                            "personalModelIds": ["model-1", "model-2"],
                            "modelOrder": ["model-2", "model-1"],
                            "api": {
                                "type": "openai",
                                "baseUrl": "https://secret.example",
                                "apiKey": "sk-test-secret"
                            }
                        }
                    },
                    {
                        "providerId": "disabled-provider",
                        "providerName": "Disabled",
                        "enabled": false,
                        "config": { "personalModelIds": ["hidden-model"] }
                    }
                ]
            },
            "modelConfigRules": {
                "providerModelRules": [
                    { "providerId": "prov-a", "modelId": "model-1", "config": {} },
                    { "providerId": "prov-a", "modelId": "model-2", "config": {} },
                    { "providerId": "disabled-provider", "modelId": "hidden-model", "config": {} }
                ],
                "manualProviderModelRules": []
            }
        }
    })
}

fn builtin_zcode_config() -> Value {
    json!({
        "schemaVersion": 1,
        "config": {
            "modelConfigRules": {
                "modelRules": [
                    {
                        "modelMatch": ".*",
                        "config": {
                            "optionSpecs": {
                                "reasoningLevel": { "values": ["disabled", "enabled"] }
                            }
                        }
                    },
                    {
                        "modelMatch": ".*model-1.*",
                        "config": {
                            "optionSpecs": {
                                "reasoningLevel": { "values": ["low", "high"] }
                            }
                        }
                    }
                ],
                "modelApiRules": [],
                "providerSiteRules": [],
                "templateModelRules": [],
                "builtinProviderModelRules": []
            }
        }
    })
}

#[tokio::test]
async fn harness_catalogs_and_zcode_model_override_align_with_contract() {
    let env = EnvRestore::save(&[
        "ZCODE_PERSONAL_PROVIDER_CONFIG_FILE",
        "MOON_ZCODE_BUILTIN_CONFIG",
        "CODEX_HOME",
        "KIMI_CODE_HOME",
        "KIMI_HOME",
    ]);
    let root = tempfile::tempdir().unwrap();
    let app = setup().await;

    // ===== zcode：provider 顺序、个人模型列表与内置思考等级 =====
    let zcode_config = root.path().join("provider_config.json");
    write_json(&zcode_config, &sample_zcode_config());
    let builtin = root.path().join("zcode-builtin.json");
    write_json(&builtin, &builtin_zcode_config());
    env.set("ZCODE_PERSONAL_PROVIDER_CONFIG_FILE", &zcode_config);
    env.set("MOON_ZCODE_BUILTIN_CONFIG", &builtin);

    let response = get(&app, "/api/harnesses/zcode/models").await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["harness"], "zcode");
    assert_eq!(response.body["available"], true);
    assert!(response.body["message"].is_null());
    let models = response.body["models"].as_array().unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0]["providerId"], "prov-a");
    assert_eq!(models[0]["providerName"], "Alpha");
    assert_eq!(models[0]["modelId"], "model-2");
    assert_eq!(models[0]["reasoningLevels"], json!(["disabled", "enabled"]));
    assert_eq!(models[1]["modelId"], "model-1");
    assert_eq!(models[1]["reasoningLevels"], json!(["low", "high"]));
    assert_eq!(
        models[0]["key"],
        Value::String("[\"prov-a\",\"model-2\"]".to_string())
    );
    let serialized = serde_json::to_string(&response.body).unwrap();
    assert!(!serialized.contains("sk-test-secret"));
    assert!(!serialized.contains("secret.example"));
    assert!(!serialized.contains("hidden-model"));
    assert!(!serialized.contains("disabled-provider"));

    // ===== Moon 供应商模型：启用供应商追加在本地模型之后，停用/无模型不产生条目 =====
    let moon_provider = post(
        &app,
        "/api/api-providers",
        json!({
            "name": "DeepSeek",
            "protocol": "anthropic",
            "baseUrl": "https://api.deepseek.com/anthropic",
            "apiKey": "sk-moon-secret",
            "enabled": true,
            "models": [
                {
                    "id": "deepseek-chat",
                    "name": "DeepSeek Chat",
                    "reasoningLevels": ["standard", "deep"],
                    "inputTypes": ["text"]
                },
                {
                    "id": "deepseek-flash",
                    "name": "DeepSeek Flash",
                    "reasoningLevels": [],
                    "inputTypes": ["text"]
                }
            ]
        }),
    )
    .await;
    assert_eq!(
        moon_provider.status,
        StatusCode::CREATED,
        "{:?}",
        moon_provider.body
    );
    for (name, body) in [
        (
            "停用供应商",
            json!({
                "name": "OffProvider",
                "protocol": "openai",
                "baseUrl": "https://off.example",
                "apiKey": "sk-off",
                "enabled": false,
                "models": [{"id": "off-model", "name": "Off", "inputTypes": ["text"]}]
            }),
        ),
        (
            "无模型供应商",
            json!({
                "name": "EmptyProvider",
                "protocol": "openai",
                "baseUrl": "https://empty.example",
                "apiKey": "sk-empty",
                "enabled": true,
                "models": []
            }),
        ),
    ] {
        let created = post(&app, "/api/api-providers", body).await;
        assert_eq!(created.status, StatusCode::CREATED, "{name}: {:?}", created.body);
    }

    let merged = get(&app, "/api/harnesses/zcode/models").await;
    assert_eq!(merged.status, StatusCode::OK, "{:?}", merged.body);
    assert_eq!(merged.body["available"], true);
    let merged_models = merged.body["models"].as_array().unwrap();
    assert_eq!(
        merged_models.len(),
        4,
        "本地 2 条 + 启用且带模型的 Moon 供应商 2 条"
    );
    assert_eq!(merged_models[2]["providerId"], "moon-1");
    assert_eq!(merged_models[2]["providerName"], "Moon DeepSeek");
    assert_eq!(merged_models[2]["modelId"], "deepseek-chat");
    assert_eq!(
        merged_models[2]["reasoningLevels"],
        json!(["standard", "deep"])
    );
    assert_eq!(merged_models[2]["defaultReasoningLevel"], "standard");
    assert_eq!(
        merged_models[2]["key"],
        Value::String("[\"moon-1\",\"deepseek-chat\"]".to_string())
    );
    assert_eq!(merged_models[3]["modelId"], "deepseek-flash");
    assert_eq!(merged_models[3]["reasoningLevels"], json!([]));
    assert!(
        merged_models[3]["defaultReasoningLevel"].is_null(),
        "未声明思考等级时 defaultReasoningLevel 为 null"
    );
    let moder = get(&app, "/api/harnesses/moder/models").await;
    assert_eq!(moder.status, StatusCode::OK, "{:?}", moder.body);
    assert_eq!(moder.body["harness"], "moder");
    assert_eq!(moder.body["available"], true);
    let moder_models = moder.body["models"].as_array().unwrap();
    assert_eq!(moder_models.len(), 2);
    assert_eq!(moder_models[0]["providerId"], "moon-1");
    assert_eq!(moder_models[0]["modelId"], "deepseek-chat");
    assert_eq!(moder_models[1]["modelId"], "deepseek-flash");
    let moder_serialized = serde_json::to_string(&moder.body).unwrap();
    assert!(!moder_serialized.contains("sk-moon-secret"));
    assert!(!moder_serialized.contains("off-model"));
    let merged_serialized = serde_json::to_string(&merged.body).unwrap();
    assert!(
        !merged_serialized.contains("sk-moon-secret"),
        "供应商密钥不得出现在目录响应"
    );
    assert!(!merged_serialized.contains("off-model"));
    assert!(!merged_serialized.contains("EmptyProvider"));

    // ===== zcode 运行期模型覆盖：副本写入 defaultModelSelection 并清理 =====
    let original_text = std::fs::read_to_string(&zcode_config).unwrap();
    let selection = ZcodeModelSelection {
        provider_id: "prov-a".to_string(),
        model_id: "model-1".to_string(),
        reasoning_level: Some("high".to_string()),
    };
    let model_override = create_zcode_model_override(&selection, None).unwrap();
    let override_path = PathBuf::from(&model_override.env[0].1);
    assert!(override_path.is_file());
    let copied: Value =
        serde_json::from_str(&std::fs::read_to_string(&override_path).unwrap()).unwrap();
    assert_eq!(
        copied["config"]["defaultModelSelection"],
        json!({
            "providerId": "prov-a",
            "modelId": "model-1",
            "options": { "reasoningLevel": "high" }
        })
    );
    assert_eq!(
        copied["config"]["providerConfigRules"]["providerRules"][0]["config"]["api"]["apiKey"],
        "sk-test-secret"
    );
    assert_eq!(
        std::fs::read_to_string(&zcode_config).unwrap(),
        original_text,
        "原配置必须保持不变"
    );
    let override_dir = override_path.parent().unwrap().to_path_buf();
    drop(model_override);
    assert!(!override_dir.exists(), "运行结束后必须清理临时配置目录");

    // ===== Moon selection 运行期覆盖：Anthropic 协议映射、密钥只进副本 =====
    let moon_provider = ApiProvider {
        id: 1,
        name: "DeepSeek".to_string(),
        protocol: ProviderProtocol::Anthropic,
        base_url: "https://api.deepseek.com/anthropic".to_string(),
        api_key: "sk-moon-secret".to_string(),
        enabled: true,
        models: vec![ProviderModel {
            id: "deepseek-chat".to_string(),
            name: "DeepSeek Chat".to_string(),
            context_window: None,
            reasoning_levels: vec!["standard".to_string(), "deep".to_string()],
            input_types: vec!["text".to_string()],
        }],
        agent_count: 0,
        created_at: 0,
        updated_at: 0,
    };
    let moon_selection = ZcodeModelSelection {
        provider_id: "moon-1".to_string(),
        model_id: "deepseek-chat".to_string(),
        reasoning_level: Some("deep".to_string()),
    };
    let moon_override = create_zcode_model_override(&moon_selection, Some(&moon_provider)).unwrap();
    let moon_override_path = PathBuf::from(&moon_override.env[0].1);
    let moon_copied: Value =
        serde_json::from_str(&std::fs::read_to_string(&moon_override_path).unwrap()).unwrap();
    let moon_rules = &moon_copied["config"]["providerConfigRules"]["providerRules"];
    let moon_rule = moon_rules
        .as_array()
        .unwrap()
        .iter()
        .find(|rule| rule["providerId"] == "moon-1")
        .expect("副本必须包含 moon-1 供应商规则");
    assert_eq!(moon_rule["config"]["api"]["type"], "anthropic-messages");
    assert_eq!(moon_rule["config"]["api"]["baseUrl"], "https://api.deepseek.com/anthropic");
    assert_eq!(moon_rule["config"]["access"]["apiKey"], "sk-moon-secret");
    assert_eq!(
        moon_copied["config"]["defaultModelSelection"],
        json!({
            "providerId": "moon-1",
            "modelId": "deepseek-chat",
            "options": { "reasoningLevel": "deep" }
        })
    );
    assert!(
        serde_json::to_string(&moon_copied["config"]["providerConfigRules"])
            .unwrap()
            .contains("sk-test-secret"),
        "副本以本机配置为底：既有供应商条目原样保留"
    );
    assert!(
        !std::fs::read_to_string(&zcode_config)
            .unwrap()
            .contains("sk-moon-secret"),
        "Moon 供应商密钥不得写入用户本机配置"
    );
    assert_eq!(
        std::fs::read_to_string(&zcode_config).unwrap(),
        original_text,
        "Moon 覆盖同样不得改动原配置"
    );
    let moon_override_dir = moon_override_path.parent().unwrap().to_path_buf();
    drop(moon_override);
    assert!(!moon_override_dir.exists(), "Moon 副本随 Cleanup 删除");

    // ===== zcode 配置缺失：available=false 且消息安全 =====
    std::env::set_var(
        "ZCODE_PERSONAL_PROVIDER_CONFIG_FILE",
        root.path().join("missing.json"),
    );
    let missing = get(&app, "/api/harnesses/zcode/models").await;
    assert_eq!(missing.status, StatusCode::OK);
    assert_eq!(
        missing.body,
        json!({
            "harness": "zcode",
            "available": false,
            "models": [],
            "message": "未找到 ZCode 模型配置"
        })
    );

    // ===== codex：本地目录、思考等级与隐藏模型过滤 =====
    let codex_dir = root.path().join("codex");
    std::fs::create_dir_all(&codex_dir).unwrap();
    write_text(
        &codex_dir.join("config.toml"),
        "model_provider = \"openai\"\nmodel_catalog_json = \"catalog.json\"\n",
    );
    write_json(
        &codex_dir.join("catalog.json"),
        &json!({
            "models": [
                {
                    "slug": "gpt-6",
                    "default_reasoning_level": "high",
                    "supported_reasoning_levels": [
                        { "effort": "low" },
                        { "effort": "medium" },
                        { "effort": "high" }
                    ],
                    "visibility": "list",
                    "supported_in_api": true,
                    "api_key": "sk-codex-secret"
                },
                { "slug": "gpt-hidden", "visibility": "hidden" },
                { "slug": "gpt-no-api", "supported_in_api": false },
                { "slug": "gpt-6", "supported_reasoning_levels": [{ "effort": "low" }] }
            ]
        }),
    );
    env.set("CODEX_HOME", &codex_dir);
    let codex = get(&app, "/api/harnesses/codex/models").await;
    assert_eq!(codex.status, StatusCode::OK);
    assert_eq!(codex.body["available"], true);
    assert_eq!(codex.body["message"], "模型列表来自 Codex 本地配置。");
    let codex_models = codex.body["models"].as_array().unwrap();
    assert_eq!(codex_models.len(), 1);
    assert_eq!(codex_models[0]["providerId"], "openai");
    assert_eq!(codex_models[0]["providerName"], "Codex");
    assert_eq!(codex_models[0]["modelId"], "gpt-6");
    assert_eq!(
        codex_models[0]["reasoningLevels"],
        json!(["low", "medium", "high"])
    );
    assert_eq!(codex_models[0]["defaultReasoningLevel"], "high");
    assert!(!serde_json::to_string(&codex.body)
        .unwrap()
        .contains("sk-codex-secret"));

    // ===== codex 目录：仅合并启用且 OpenAI 协议的 Moon 供应商模型 =====
    let codex_provider = post(
        &app,
        "/api/api-providers",
        json!({
            "name": "SiliconFlow",
            "protocol": "openai",
            "baseUrl": "https://api.siliconflow.cn/v1",
            "apiKey": "sk-codex-moon-secret",
            "enabled": true,
            "models": [
                {
                    "id": "deepseek-v4",
                    "name": "DeepSeek V4",
                    "reasoningLevels": ["low", "high"],
                    "inputTypes": ["text"]
                }
            ]
        }),
    )
    .await;
    assert_eq!(
        codex_provider.status,
        StatusCode::CREATED,
        "{:?}",
        codex_provider.body
    );

    let codex_merged = get(&app, "/api/harnesses/codex/models").await;
    assert_eq!(codex_merged.status, StatusCode::OK, "{:?}", codex_merged.body);
    let codex_models = codex_merged.body["models"].as_array().unwrap();
    assert_eq!(
        codex_models.len(),
        2,
        "本地 gpt-6 + moon-4（OpenAI 启用带模型）：{codex_models:?}"
    );
    assert_eq!(codex_models[0]["modelId"], "gpt-6");
    assert_eq!(codex_models[1]["providerId"], "moon-4");
    assert_eq!(codex_models[1]["providerName"], "Moon SiliconFlow");
    assert_eq!(codex_models[1]["modelId"], "deepseek-v4");
    assert_eq!(
        codex_models[1]["reasoningLevels"],
        json!(["low", "high"])
    );
    assert_eq!(codex_models[1]["defaultReasoningLevel"], "low");
    let codex_serialized = serde_json::to_string(&codex_merged.body).unwrap();
    assert!(
        !codex_serialized.contains("sk-codex-moon-secret"),
        "codex 目录不得泄漏供应商密钥"
    );
    assert!(
        !codex_serialized.contains("moon-1"),
        "Anthropic 协议供应商不得出现在 codex 目录"
    );

    // zcode 目录不受影响：双协议供应商全部出现（本地2 + moon-1 两条 + moon-4 一条）。
    // 前面「配置缺失」段把 env 指向了 missing.json，先恢复有效配置再查询。
    env.set("ZCODE_PERSONAL_PROVIDER_CONFIG_FILE", &zcode_config);
    let zcode_remerged = get(&app, "/api/harnesses/zcode/models").await;
    let zcode_models = zcode_remerged.body["models"].as_array().unwrap();
    assert_eq!(zcode_models.len(), 5, "{zcode_models:?}");
    assert_eq!(zcode_models[4]["providerId"], "moon-4");

    // ===== kimi-code：模型节、多行思考等级与运行缺口提示 =====
    let kimi_dir = root.path().join("kimi");
    std::fs::create_dir_all(&kimi_dir).unwrap();
    write_text(
        &kimi_dir.join("config.toml"),
        &[
            r#"default_model = "moonshot/kimi-k3""#,
            "",
            r#"[models."moonshot/kimi-k3"]"#,
            r#"provider = "moonshot""#,
            r#"model = "kimi-k3""#,
            "support_efforts = [",
            r#"  "low","#,
            r#"  "medium", # 注释不影响解析"#,
            r#"  "high","#,
            "]",
            r#"default_effort = "medium""#,
            r#"api_key = "sk-kimi-secret" # 不得出现在结果中"#,
            "",
            r#"[models."custom/provider-model"]"#,
            "support_efforts = []",
            "",
            "[models.plain]",
            r#"model = "plain-model""#,
        ]
        .join("\n"),
    );
    std::env::remove_var("KIMI_HOME");
    env.set("KIMI_CODE_HOME", &kimi_dir);
    let kimi = get(&app, "/api/harnesses/kimi-code/models").await;
    assert_eq!(kimi.status, StatusCode::OK);
    assert_eq!(kimi.body["available"], true);
    assert!(kimi.body["message"]
        .as_str()
        .unwrap()
        .contains("运行适配器尚未实现"));
    let kimi_models = kimi.body["models"].as_array().unwrap();
    assert_eq!(kimi_models.len(), 3);
    assert_eq!(kimi_models[0]["providerId"], "moonshot");
    assert_eq!(kimi_models[0]["modelId"], "kimi-k3");
    assert_eq!(
        kimi_models[0]["reasoningLevels"],
        json!(["low", "medium", "high"])
    );
    assert_eq!(kimi_models[0]["defaultReasoningLevel"], "medium");
    assert_eq!(kimi_models[1]["providerId"], "custom");
    assert_eq!(kimi_models[1]["modelId"], "provider-model");
    assert_eq!(kimi_models[2]["providerId"], "plain");
    assert_eq!(kimi_models[2]["modelId"], "plain-model");
    assert!(!serde_json::to_string(&kimi.body)
        .unwrap()
        .contains("sk-kimi-secret"));

    // ===== fake 与非法 harness =====
    let fake = get(&app, "/api/harnesses/fake/models").await;
    assert_eq!(fake.status, StatusCode::OK);
    assert_eq!(fake.body["available"], false);
    assert_eq!(fake.body["models"], json!([]));
    assert!(fake.body["message"].as_str().unwrap().contains("fake"));

    let invalid = get(&app, "/api/harnesses/gpt-4/models").await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid.body["error"]["code"], "VALIDATION_FAILED");
    assert!(invalid.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("harness"));
}
