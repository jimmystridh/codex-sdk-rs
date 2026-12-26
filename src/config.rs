use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use crate::{ApprovalRequest, ApprovalResponse, AsyncApprovalHandler, VERSION};

/// Synchronous callback invoked on the stdout reader. Return promptly to keep other
/// turns moving. Use [`CodexConfig::with_async_approval_handler`] for UI input.
pub type ApprovalHandler =
    Arc<dyn Fn(&str, Option<&Value>) -> crate::Result<Value> + Send + Sync + 'static>;

/// Configuration for launching and identifying the local Codex runtime.
#[derive(Clone)]
pub struct CodexConfig {
    pub codex_bin: Option<PathBuf>,
    pub launch_args_override: Option<Vec<OsString>>,
    pub config_overrides: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: HashMap<OsString, OsString>,
    pub client_name: String,
    pub client_title: String,
    pub client_version: String,
    pub experimental_api: bool,
    /// Synchronous Python-compatible handler used when no async handler is installed.
    /// The default accepts command and file approvals and returns `{}` otherwise.
    pub approval_handler: ApprovalHandler,
    /// Rust extension. Replaces the synchronous handler for all server requests.
    pub async_approval_handler: Option<AsyncApprovalHandler>,
}

impl CodexConfig {
    /// Handle server requests concurrently on the client's Tokio runtime.
    ///
    /// The handler takes precedence over [`Self::approval_handler`]. Await UI input
    /// without blocking a Tokio worker. Pending futures are dropped when Codex
    /// resolves the request or the connection closes. Return [`ApprovalResponse::Decline`]
    /// when a prompt is dismissed. Handler errors are sent back to Codex.
    ///
    /// Select [`ApprovalMode::User`](crate::ApprovalMode::User) separately to route
    /// on-request escalations to the user. For example, forward each prompt to a UI
    /// with a dedicated reply channel and decline if the UI disconnects.
    ///
    /// ```
    /// use codex_sdk_rs::{ApprovalRequest, ApprovalResponse, CodexConfig};
    /// use tokio::sync::{mpsc, oneshot};
    ///
    /// type Prompt = (ApprovalRequest, oneshot::Sender<ApprovalResponse>);
    /// let (ui, prompts) = mpsc::channel::<Prompt>(8);
    /// let config = CodexConfig::default().with_async_approval_handler(move |request| {
    ///     let ui = ui.clone();
    ///     async move {
    ///         let (reply, answer) = oneshot::channel();
    ///         if ui.send((request, reply)).await.is_err() {
    ///             return Ok(ApprovalResponse::Decline);
    ///         }
    ///         Ok(answer.await.unwrap_or(ApprovalResponse::Decline))
    ///     }
    /// });
    /// ```
    #[must_use]
    pub fn with_async_approval_handler<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(ApprovalRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = crate::Result<ApprovalResponse>> + Send + 'static,
    {
        self.async_approval_handler = Some(Arc::new(move |request| Box::pin(handler(request))));
        self
    }
}

impl std::fmt::Debug for CodexConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let config_keys: Vec<_> = self
            .config_overrides
            .iter()
            .map(|setting| setting.split_once('=').map_or(&**setting, |(key, _)| key))
            .collect();
        f.debug_struct("CodexConfig")
            .field("codex_bin", &self.codex_bin)
            .field("launch_args_override", &self.launch_args_override)
            .field("config_overrides", &config_keys)
            .field("cwd", &self.cwd)
            .field("env", &self.env.keys())
            .field("client_name", &self.client_name)
            .field("client_title", &self.client_title)
            .field("client_version", &self.client_version)
            .field("experimental_api", &self.experimental_api)
            .field("approval_handler", &"<callback>")
            .field(
                "async_approval_handler",
                &self.async_approval_handler.is_some(),
            )
            .finish()
    }
}

impl Default for CodexConfig {
    fn default() -> Self {
        Self {
            codex_bin: None,
            launch_args_override: None,
            config_overrides: Vec::new(),
            cwd: None,
            env: HashMap::new(),
            client_name: "codex_rust_sdk".into(),
            client_title: "Codex Rust SDK".into(),
            client_version: VERSION.into(),
            experimental_api: true,
            async_approval_handler: None,
            approval_handler: Arc::new(|method, _params| {
                Ok(match method {
                    "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                        serde_json::json!({"decision": "accept"})
                    }
                    _ => serde_json::json!({}),
                })
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_debuggable_and_answer_supported_approvals() {
        let config = CodexConfig::default();
        let debug = format!("{config:?}");
        assert!(debug.contains("codex_rust_sdk"));
        assert!(debug.contains("<callback>"));
        assert_eq!(
            (config.approval_handler)("item/fileChange/requestApproval", None).unwrap(),
            serde_json::json!({"decision":"accept"})
        );
        assert_eq!(
            (config.approval_handler)("future/request", None).unwrap(),
            serde_json::json!({})
        );
    }

    #[test]
    fn debug_output_names_settings_without_their_values() {
        let mut config = CodexConfig {
            config_overrides: vec!["provider.token=\"override-secret\"".into(), "flag".into()],
            ..CodexConfig::default()
        };
        config
            .env
            .insert("OPENAI_API_KEY".into(), "env-secret".into());

        let debug = format!("{config:?}");
        assert!(!debug.contains("secret"), "{debug}");
        assert!(debug.contains("OPENAI_API_KEY"));
        assert!(debug.contains("provider.token"));
        assert!(debug.contains("flag"));
    }
}
