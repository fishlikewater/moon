//! workflows 领域测试 suite：合并独立 target，复用一次 lib 链接。

mod common;

#[path = "cases/workflows_api.rs"]
mod workflows_api;

#[path = "cases/workflow_interactions.rs"]
mod workflow_interactions;

#[path = "cases/webhooks_api.rs"]
mod webhooks_api;

#[path = "cases/sources_api.rs"]
mod sources_api;

#[path = "cases/callbacks_api.rs"]
mod callbacks_api;

#[path = "cases/ws_events.rs"]
mod ws_events;

#[path = "cases/queue_api.rs"]
mod queue_api;

#[path = "cases/queue_interactions.rs"]
mod queue_interactions;

#[path = "cases/queue_persistence.rs"]
mod queue_persistence;

#[path = "cases/queue_states.rs"]
mod queue_states;
