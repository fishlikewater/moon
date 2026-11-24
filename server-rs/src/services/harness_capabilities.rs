//! harness 运行时能力声明查询。
//!
//! 内置 harness 使用领域层真值表；自定义 ACP 条目由最近一次探测快照推导。
//! 本服务只读，不触发探测、不写库。

use serde::Serialize;

use crate::domain::agent::HarnessKind;
use crate::domain::harness_capabilities::HarnessCapabilities;
use crate::error::AppResult;
use crate::store::CustomHarnessStore;

/// 一个内置 harness 的声明。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinHarnessCapabilities {
    pub kind: HarnessKind,
    pub capabilities: HarnessCapabilities,
}

/// 一个自定义 ACP agent 的推导声明。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomHarnessCapabilities {
    pub id: i64,
    pub name: String,
    /// 最近一次成功探测时间；未探测或探测失败后为 null。
    pub probed_at: Option<i64>,
    pub capabilities: HarnessCapabilities,
}

/// `GET /api/harnesses/capabilities` 响应。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessCapabilityList {
    pub builtin: Vec<BuiltinHarnessCapabilities>,
    pub custom: Vec<CustomHarnessCapabilities>,
}

/// 聚合五个内置声明与注册表里的全部自定义条目。
pub async fn list_harness_capabilities(
    store: &CustomHarnessStore,
) -> AppResult<HarnessCapabilityList> {
    let builtin = HarnessKind::ALL
        .iter()
        .map(|kind| BuiltinHarnessCapabilities {
            kind: *kind,
            capabilities: HarnessCapabilities::for_builtin(*kind),
        })
        .collect();
    let custom = store
        .list()
        .await?
        .into_iter()
        .map(|harness| CustomHarnessCapabilities {
            id: harness.id,
            name: harness.name,
            probed_at: harness.probed_at,
            capabilities: HarnessCapabilities::for_acp(harness.capabilities.as_ref()),
        })
        .collect();
    Ok(HarnessCapabilityList { builtin, custom })
}
