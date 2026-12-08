//! core 领域测试 suite：合并独立 target，复用一次 lib 链接。

mod common;

#[path = "cases/access_guard.rs"]
mod access_guard;

#[path = "cases/health.rs"]
mod health;

#[path = "cases/settings_api.rs"]
mod settings_api;

#[path = "cases/migrations.rs"]
mod migrations;

#[path = "cases/data_migration.rs"]
mod data_migration;

#[path = "cases/process_platform.rs"]
mod process_platform;

#[path = "cases/cli_mcp.rs"]
mod cli_mcp;

#[path = "cases/diagnostics_api.rs"]
mod diagnostics_api;

#[path = "cases/tasks_module.rs"]
mod tasks_module;

#[path = "cases/tasks_timeline.rs"]
mod tasks_timeline;

#[path = "cases/routines.rs"]
mod routines;

#[path = "cases/usage_api.rs"]
mod usage_api;

#[path = "cases/api_agents_rooms.rs"]
mod api_agents_rooms;

#[path = "cases/api_providers_api.rs"]
mod api_providers_api;

#[path = "cases/api_sessions.rs"]
mod api_sessions;
