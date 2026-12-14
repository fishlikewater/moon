//! runs 领域测试 suite：合并独立 target，复用一次 lib 链接。

mod common;

#[path = "cases/active_runs.rs"]
mod active_runs;

#[path = "cases/run_cancel.rs"]
mod run_cancel;

#[path = "cases/run_failures.rs"]
mod run_failures;

#[path = "cases/run_timeout_setting.rs"]
mod run_timeout_setting;

#[path = "cases/runs_changes.rs"]
mod runs_changes;

#[path = "cases/run_activities.rs"]
mod run_activities;

#[path = "cases/remote_access.rs"]
mod remote_access;

#[path = "cases/remote_server.rs"]
mod remote_server;

#[path = "cases/attachments_api.rs"]
mod attachments_api;

#[path = "cases/executor_api.rs"]
mod executor_api;
