//! rooms 领域测试 suite：合并独立 target，复用一次 lib 链接。

mod common;

#[path = "cases/chat_flow.rs"]
mod chat_flow;

#[path = "cases/message_idempotency.rs"]
mod message_idempotency;

#[path = "cases/message_interactions.rs"]
mod message_interactions;

#[path = "cases/threads.rs"]
mod threads;

#[path = "cases/direct_chat_api.rs"]
mod direct_chat_api;

#[path = "cases/collaboration_flow.rs"]
mod collaboration_flow;

#[path = "cases/discussion_flow.rs"]
mod discussion_flow;

#[path = "cases/orchestrator.rs"]
mod orchestrator;

#[path = "cases/context_usage.rs"]
mod context_usage;

#[path = "cases/context_visibility.rs"]
mod context_visibility;

#[path = "cases/room_files.rs"]
mod room_files;

#[path = "cases/suggestions_api.rs"]
mod suggestions_api;

#[path = "cases/worktrees.rs"]
mod worktrees;

#[path = "cases/checkpoints.rs"]
mod checkpoints;

#[path = "cases/cleanup_recovery.rs"]
mod cleanup_recovery;

#[path = "cases/read_state_api.rs"]
mod read_state_api;

#[path = "cases/inbox_api.rs"]
mod inbox_api;

#[path = "cases/onboarding_api.rs"]
mod onboarding_api;

#[path = "cases/rooms_archive.rs"]
mod rooms_archive;

#[path = "cases/notifications_api.rs"]
mod notifications_api;

#[path = "cases/search_api.rs"]
mod search_api;
