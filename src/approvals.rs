//! Interactive approval and input requests. This module extends the pinned Python SDK.
//!
//! Register a handler with [`CodexConfig::with_async_approval_handler`](crate::CodexConfig::with_async_approval_handler).
//! Select [`ApprovalMode::User`](crate::ApprovalMode::User) for on-request human review.
//! Codex owns the approval policy and sandbox. The handler answers requests Codex sends.
//!
//! | [`ApprovalRequest`] | [`ApprovalResponse`] |
//! |---|---|
//! | `Command` or `FileChange` | `Decision` with an [`ApprovalDecision`] |
//! | `Permissions` | `Permissions` with an approved subset and [`PermissionGrantScope`] |
//! | `UserInput` | `UserInput` with answers keyed by question ID |
//! | `Elicitation` | `Elicitation` with an [`ElicitationAction`], content and metadata |
//! | `Other` | `Raw` with the exact result for a method you support |
//!
//! Return [`ApprovalResponse::Decline`] for unhandled requests. Outstanding handlers
//! are cancelled on `serverRequest/resolved` and transport shutdown.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{Error, Result};

/// An owned request can be sent to a UI while the transport continues reading.
pub type AsyncApprovalHandler = Arc<
    dyn Fn(ApprovalRequest) -> Pin<Box<dyn Future<Output = Result<ApprovalResponse>> + Send>>
        + Send
        + Sync,
>;

const COMMAND: &str = "item/commandExecution/requestApproval";
const FILE: &str = "item/fileChange/requestApproval";
const PERMISSIONS: &str = "item/permissions/requestApproval";
const INPUT: &str = "item/tool/requestUserInput";
const ELICITATION: &str = "mcpServer/elicitation/request";

/// Incoming app-server request. Each invocation has its own reply, even for the same item.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ApprovalRequest {
    Command(CommandApproval),
    FileChange(FileChangeApproval),
    Permissions(PermissionRequest),
    UserInput(UserInputRequest),
    Elicitation(McpElicitation),
    /// A method without a typed representation in this SDK.
    Other {
        method: String,
        params: Value,
    },
}

/// A command, terminal input or network access request. Some requests omit the command.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandApproval {
    pub thread_id: String,
    pub turn_id: String,
    pub item_id: String,
    pub approval_id: Option<String>,
    pub kind: Option<String>,
    pub command: Option<String>,
    pub cwd: Option<String>,
    pub reason: Option<String>,
    pub network_approval_context: Option<NetworkApprovalContext>,
    /// Includes command actions and proposed policy amendments when supplied.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct NetworkApprovalContext {
    pub host: String,
    pub protocol: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Use the item ID to look up the proposed changes in the turn stream.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChangeApproval {
    pub thread_id: String,
    pub turn_id: String,
    pub item_id: String,
    pub reason: Option<String>,
    pub grant_root: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequest {
    pub thread_id: String,
    pub turn_id: String,
    pub item_id: String,
    pub cwd: String,
    pub reason: Option<String>,
    pub permissions: PermissionProfile,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Return only the permissions the user granted. The default grants nothing.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionProfile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<NetworkPermissions>,
    /// Codex supports both path lists and structured sandbox entries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_system: Option<Map<String, Value>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct NetworkPermissions {
    pub enabled: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionGrantScope {
    Turn,
    Session,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserInputRequest {
    pub thread_id: String,
    pub turn_id: String,
    pub item_id: String,
    pub questions: Vec<UserInputQuestion>,
    pub is_blocking: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserInputQuestion {
    pub id: String,
    pub header: String,
    pub question: String,
    #[serde(default)]
    pub is_other: bool,
    #[serde(default)]
    pub is_secret: bool,
    pub options: Option<Vec<UserInputOption>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct UserInputOption {
    pub label: String,
    pub description: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A form or URL prompt from an MCP server. It can arrive outside a turn.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpElicitation {
    pub thread_id: String,
    pub turn_id: Option<String>,
    pub server_name: String,
    pub mode: String,
    pub message: String,
    pub requested_schema: Option<Value>,
    pub url: Option<String>,
    pub elicitation_id: Option<String>,
    #[serde(rename = "_meta")]
    pub meta: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Decisions for command execution and file changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalDecision {
    Accept,
    /// Ask Codex to remember this decision within its native session scope.
    AcceptForSession,
    Decline,
    Cancel,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ElicitationAction {
    Accept,
    Decline,
    Cancel,
}

/// Reply to one request. A mismatched reply produces a JSON-RPC error.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ApprovalResponse {
    /// Decline an approval or elicitation, grant no permissions, or return no answers.
    /// Unsupported methods receive a method-not-found error.
    Decline,
    Decision(ApprovalDecision),
    Permissions {
        permissions: PermissionProfile,
        scope: PermissionGrantScope,
    },
    /// A list of answers per question ID.
    UserInput(BTreeMap<String, Vec<String>>),
    Elicitation {
        action: ElicitationAction,
        content: Option<Value>,
        meta: Option<Value>,
    },
    /// An exact result object for custom methods or newer protocol features.
    Raw(Value),
}

impl ApprovalRequest {
    pub(crate) fn decode(method: &str, params: Value) -> serde_json::Result<Self> {
        Ok(match method {
            COMMAND => Self::Command(serde_json::from_value(params)?),
            FILE => Self::FileChange(serde_json::from_value(params)?),
            PERMISSIONS => Self::Permissions(serde_json::from_value(params)?),
            INPUT => Self::UserInput(serde_json::from_value(params)?),
            ELICITATION => Self::Elicitation(serde_json::from_value(params)?),
            _ => Self::Other {
                method: method.to_owned(),
                params,
            },
        })
    }
}

impl ApprovalResponse {
    pub(crate) fn encode(self, method: &str) -> Result<Value> {
        Ok(match (method, self) {
            (_, Self::Raw(result)) => result,
            (COMMAND | FILE, Self::Decision(decision)) => json!({ "decision": decision }),
            (COMMAND | FILE, Self::Decline) => json!({ "decision": "decline" }),
            (PERMISSIONS, Self::Permissions { permissions, scope }) => {
                json!({ "permissions": permissions, "scope": scope })
            }
            (PERMISSIONS, Self::Decline) => json!({ "permissions": {}, "scope": "turn" }),
            (INPUT, Self::UserInput(answers)) => {
                let answers: Map<_, _> = answers
                    .into_iter()
                    .map(|(id, values)| (id, json!({ "answers": values })))
                    .collect();
                json!({ "answers": answers })
            }
            (INPUT, Self::Decline) => json!({ "answers": {} }),
            (
                ELICITATION,
                Self::Elicitation {
                    action,
                    content,
                    meta,
                },
            ) => {
                json!({ "action": action, "content": content, "_meta": meta })
            }
            (ELICITATION, Self::Decline) => {
                json!({ "action": "decline", "content": null, "_meta": null })
            }
            (_, Self::Decline) => {
                return Err(crate::JsonRpcError::new(
                    -32601,
                    format!("Unsupported method {method}"),
                    None,
                )
                .into());
            }
            _ => {
                return Err(Error::InvalidConfiguration(format!(
                    "Incorrect approval response for {method}"
                )));
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decline_grants_nothing_and_mismatched_answers_are_errors() {
        for (method, result) in [
            (COMMAND, json!({"decision":"decline"})),
            (FILE, json!({"decision":"decline"})),
            (PERMISSIONS, json!({"permissions":{}, "scope":"turn"})),
            (INPUT, json!({"answers":{}})),
            (
                ELICITATION,
                json!({"action":"decline", "content":null, "_meta":null}),
            ),
        ] {
            assert_eq!(ApprovalResponse::Decline.encode(method).unwrap(), result);
        }
        let decision = ApprovalResponse::Decision(ApprovalDecision::Accept);
        assert!(decision.encode(PERMISSIONS).is_err());
    }
}
