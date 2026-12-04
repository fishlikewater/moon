//! acp 领域测试 suite：合并独立 target，复用一次 lib 链接。

mod common;

#[path = "cases/acp_adapter.rs"]
mod acp_adapter;

#[path = "cases/acp_auth.rs"]
mod acp_auth;

#[path = "cases/approval_acp.rs"]
mod approval_acp;

#[path = "cases/approval_api.rs"]
mod approval_api;

#[path = "cases/approval_persistence.rs"]
mod approval_persistence;

#[path = "cases/approval_zcode.rs"]
mod approval_zcode;

#[path = "cases/frame_recording.rs"]
mod frame_recording;

#[path = "cases/frame_replay.rs"]
mod frame_replay;

#[path = "cases/real_cli_smoke.rs"]
mod real_cli_smoke;

#[path = "cases/real_frame_capture.rs"]
mod real_frame_capture;
