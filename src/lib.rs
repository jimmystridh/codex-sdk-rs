//! Rust port of the public `OpenAI Codex` Python SDK.
//!
//! [`AsyncCodex`] is the asynchronous client. With the default `blocking`
//! feature, [`Codex`] provides the synchronous API familiar to Python SDK
//! users.
//!
//! Rust also supports [interactive approval handlers](approvals) on both clients.

pub mod approvals;
mod async_client;
#[cfg(feature = "blocking")]
mod blocking;
mod config;
mod error;
mod options;
mod transport;
mod types;

pub use approvals::*;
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
    CollaborationMode, CollaborationSettings, ThreadForkOptions, ThreadListOptions,
    ThreadResumeOptions, ThreadStartOptions, TurnOptions,
};
pub use types::*;

/// Crate version sent in the app-server initialize handshake by default.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Exact `openai/codex` revision used for this port's Python SDK contract.
pub const UPSTREAM_PYTHON_SDK_COMMIT: &str = "cc8ab2ea5654c15673ca3095fee461c88429a0c3";
