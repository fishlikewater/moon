//! agents 领域测试 suite：合并独立 target，复用一次 lib 链接。

mod common;

#[path = "cases/agent_builder.rs"]
mod agent_builder;

#[path = "cases/agent_profile_api.rs"]
mod agent_profile_api;

#[path = "cases/agent_memory_api.rs"]
mod agent_memory_api;

#[path = "cases/agent_status.rs"]
mod agent_status;

#[path = "cases/agent_workspace.rs"]
mod agent_workspace;

#[path = "cases/adapters.rs"]
mod adapters;

#[path = "cases/model_fallback.rs"]
mod model_fallback;

#[path = "cases/harness_binaries.rs"]
mod harness_binaries;

#[path = "cases/harness_capabilities_api.rs"]
mod harness_capabilities_api;

#[path = "cases/harness_models.rs"]
mod harness_models;

#[path = "cases/skills_api.rs"]
mod skills_api;

#[path = "cases/skills_binding.rs"]
mod skills_binding;

#[path = "cases/skills_prompt.rs"]
mod skills_prompt;

#[path = "cases/custom_harnesses_api.rs"]
mod custom_harnesses_api;
