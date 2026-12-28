use serde::Serialize;
use serde_json::{Map, Value};

use crate::{
    ApprovalMode, ApprovalsReviewer, AskForApproval, AskForApprovalValue, CodexConfig, Error,
    Personality, ReasoningEffort, ReasoningSummary, Sandbox, SortDirection, ThreadListCwdFilter,
    ThreadSortKey, ThreadSource, ThreadSourceKind, ThreadStartSource,
};

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadStartOptions {
    #[serde(skip)]
    pub approval_mode: ApprovalMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_instructions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub developer_instructions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ephemeral: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub personality: Option<Personality>,
    #[serde(skip)]
    pub sandbox: Option<Sandbox>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_start_source: Option<ThreadStartSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_source: Option<ThreadSource>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadListOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<ThreadListCwdFilter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_providers: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_term: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort_direction: Option<SortDirection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort_key: Option<ThreadSortKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_kinds: Option<Vec<ThreadSourceKind>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_state_db_only: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadResumeOptions {
    #[serde(skip)]
    pub approval_mode: Option<ApprovalMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_instructions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub developer_instructions: Option<String>,
    #[serde(skip)]
    pub include_turns: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub personality: Option<Personality>,
    #[serde(skip)]
    pub sandbox: Option<Sandbox>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadForkOptions {
    #[serde(skip)]
    pub approval_mode: Option<ApprovalMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_instructions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub developer_instructions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ephemeral: Option<bool>,
    #[serde(skip)]
    pub include_turns: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,
    #[serde(skip)]
    pub sandbox: Option<Sandbox>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_source: Option<ThreadSource>,
}

/// Native collaboration mode for a turn. Send Default to exit Plan explicitly.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "mode", content = "settings", rename_all = "lowercase")]
pub enum CollaborationMode {
    Default(CollaborationSettings),
    Plan(CollaborationSettings),
}

/// The app-server uses `snake_case` inside `collaborationMode.settings`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CollaborationSettings {
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collaboration_mode: Option<CollaborationMode>,
    #[serde(skip)]
    pub approval_mode: Option<ApprovalMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<ReasoningEffort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub personality: Option<Personality>,
    #[serde(skip)]
    pub sandbox: Option<Sandbox>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    #[serde(rename = "turnTrigger", skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<ReasoningSummary>,
    #[serde(rename = "serviceTierForTurn", skip_serializing_if = "Option::is_none")]
    pub turn_service_tier: Option<String>,
}

pub(crate) fn serialize_options<T: Serialize>(options: &T) -> crate::Result<Map<String, Value>> {
    let Value::Object(values) = serde_json::to_value(options)? else {
        return Err(Error::InvalidConfiguration(
            "options must serialize as an object".into(),
        ));
    };
    Ok(values)
}

impl CodexConfig {
    pub(crate) fn apply_approval_mode(
        &self,
        values: &mut Map<String, Value>,
        mode: Option<&ApprovalMode>,
    ) -> crate::Result<()> {
        let on_request = AskForApproval::Preset(AskForApprovalValue::OnRequest);
        let (policy, reviewer) = match mode {
            None => return Ok(()),
            Some(ApprovalMode::AutoReview) => (&on_request, ApprovalsReviewer::AutoReview),
            Some(ApprovalMode::User) => (&on_request, ApprovalsReviewer::User),
            Some(ApprovalMode::Custom { policy, reviewer }) => (policy, *reviewer),
            Some(ApprovalMode::DenyAll) => {
                values.insert("approvalPolicy".into(), Value::String("never".into()));
                return Ok(());
            }
        };
        if reviewer == ApprovalsReviewer::User && self.async_approval_handler.is_none() {
            return Err(Error::InvalidConfiguration(
                "User review requires CodexConfig::with_async_approval_handler".into(),
            ));
        }
        values.insert("approvalPolicy".into(), serde_json::to_value(policy)?);
        values.insert("approvalsReviewer".into(), serde_json::to_value(reviewer)?);
        Ok(())
    }
}

pub(crate) fn apply_sandbox_mode(values: &mut Map<String, Value>, sandbox: Option<Sandbox>) {
    if let Some(sandbox) = sandbox {
        values.insert("sandbox".into(), Value::String(sandbox.mode().into()));
    }
}

pub(crate) fn apply_sandbox_policy(values: &mut Map<String, Value>, sandbox: Option<Sandbox>) {
    if let Some(sandbox) = sandbox {
        values.insert("sandboxPolicy".into(), sandbox.policy());
    }
}

pub(crate) fn apply_history_selection(
    values: &mut Map<String, Value>,
    include_turns: Option<bool>,
) {
    if let Some(include_turns) = include_turns {
        values.insert("excludeTurns".into(), Value::Bool(!include_turns));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Serializer;
    use serde_json::json;

    #[test]
    fn native_plan_and_explicit_return_to_default() {
        let mut options = TurnOptions::default();
        assert!(
            serialize_options(&options)
                .unwrap()
                .get("collaborationMode")
                .is_none()
        );
        let mut settings = CollaborationSettings {
            model: "fixture".into(),
            reasoning_effort: Some(ReasoningEffort::Low),
        };
        options.collaboration_mode = Some(CollaborationMode::Plan(settings.clone()));
        assert_eq!(
            serialize_options(&options).unwrap()["collaborationMode"],
            json!({"mode":"plan","settings":{"model":"fixture","reasoning_effort":"low"}})
        );
        settings.reasoning_effort = None;
        options.collaboration_mode = Some(CollaborationMode::Default(settings));
        assert_eq!(
            serialize_options(&options).unwrap()["collaborationMode"],
            json!({"mode":"default","settings":{"model":"fixture"}})
        );
    }

    struct Scalar;

    impl Serialize for Scalar {
        fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            serializer.serialize_bool(true)
        }
    }

    #[test]
    fn option_helpers_encode_all_approval_and_sandbox_modes() {
        let mut values = Map::new();
        let config = CodexConfig::default();
        config.apply_approval_mode(&mut values, None).unwrap();
        apply_sandbox_mode(&mut values, None);
        apply_sandbox_policy(&mut values, None);
        apply_history_selection(&mut values, None);
        assert!(values.is_empty());

        config
            .apply_approval_mode(&mut values, Some(&ApprovalMode::AutoReview))
            .unwrap();
        assert_eq!(values["approvalPolicy"], "on-request");
        assert_eq!(values["approvalsReviewer"], "auto_review");

        config
            .apply_approval_mode(&mut values, Some(&ApprovalMode::DenyAll))
            .unwrap();
        assert_eq!(values["approvalPolicy"], "never");
        apply_sandbox_mode(&mut values, Some(Sandbox::FullAccess));
        assert_eq!(values["sandbox"], "danger-full-access");
        apply_sandbox_policy(&mut values, Some(Sandbox::WorkspaceWrite));
        assert_eq!(
            values["sandboxPolicy"],
            json!({
                "excludeSlashTmp":false,
                "excludeTmpdirEnvVar":false,
                "networkAccess":false,
                "type":"workspaceWrite",
                "writableRoots":[]
            })
        );
        apply_history_selection(&mut values, Some(true));
        assert_eq!(values["excludeTurns"], false);
        apply_history_selection(&mut values, Some(false));
        assert_eq!(values["excludeTurns"], true);
    }

    #[test]
    fn serialize_options_rejects_non_objects() {
        assert!(matches!(
            serialize_options(&Scalar),
            Err(Error::InvalidConfiguration(message))
                if message == "options must serialize as an object"
        ));
    }
}
