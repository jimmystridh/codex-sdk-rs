//! Rust port of the public `OpenAI Codex` Python SDK.
//!
//! [`AsyncCodex`] is the asynchronous client. With the default `blocking`
//! feature, [`Codex`] provides the synchronous API familiar to Python SDK
//! users.

mod async_client;
#[cfg(feature = "blocking")]
mod blocking;
mod config;
mod error;
mod options;
mod transport;
mod types;

pub use async_client::{
    AsyncChatgptLoginHandle, AsyncCodex, AsyncDeviceCodeLoginHandle, AsyncThread, AsyncTurnHandle,
    TurnStream, retry_on_overload,
};
#[cfg(feature = "blocking")]
pub use blocking::{
    ChatgptLoginHandle, Codex, DeviceCodeLoginHandle, Thread, TurnHandle, TurnIter,
};
pub use config::{ApprovalHandler, CodexConfig};
pub use error::{Error, JsonRpcError, JsonRpcErrorKind, Result, is_retryable_error};
pub use options::{
    ThreadForkOptions, ThreadListOptions, ThreadResumeOptions, ThreadStartOptions, TurnOptions,
};
pub use types::*;

/// Crate version sent in the app-server initialize handshake by default.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Exact `openai/codex` revision used for this port's Python SDK contract.
pub const UPSTREAM_PYTHON_SDK_COMMIT: &str = "f0c30e528a54bdf0fa9a4d52ff74b34383434811";
