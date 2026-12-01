//! harness 适配器统一接口。
//!
//! 适配器只做 I/O 转换：不写库、不发 WS，调用方负责持久化与广播。

use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use futures_core::Stream;

use crate::domain::agent::HarnessKind;
use crate::domain::interaction::InteractionBroker;
use crate::domain::run_event::{RunEvent, RunInput};
use crate::error::AppResult;

pub type EventStream = Pin<Box<dyn Stream<Item = AppResult<RunEvent>> + Send>>;

pub trait HarnessAdapter: Send + Sync {
    fn kind(&self) -> HarnessKind;
    fn run(&self, input: RunInput) -> EventStream;

    /// 带交互通道运行；默认忽略通道与取消标志，保持 `run` 的既有行为。
    ///
    /// 只有需要人工决策的适配器（zcode app-server、ACP）覆盖该方法；
    /// codex 的 `interactiveApproval` 为 false，不参与审批。
    fn run_with_interactions(
        &self,
        input: RunInput,
        interactions: Option<Arc<dyn InteractionBroker>>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> EventStream {
        let _ = interactions;
        let _ = cancel;
        self.run(input)
    }
}
