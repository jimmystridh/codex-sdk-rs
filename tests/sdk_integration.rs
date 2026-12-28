use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[cfg(feature = "blocking")]
use codex_sdk_rs::{Account, Codex, NotificationPayload};
use codex_sdk_rs::{
    ApprovalDecision, ApprovalMode, ApprovalRequest, ApprovalResponse, ApprovalsReviewer,
    AskForApproval, AskForApprovalValue, AsyncCodex, CodexConfig, Error, ExternalMessage,
    InputItem, Personality, ReasoningEffort, Sandbox, ThreadForkOptions, ThreadListOptions,
    ThreadResumeOptions, ThreadSource, ThreadStartOptions, TurnOptions, TurnStatus,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};
use tempfile::TempDir;

struct MockRuntime {
    _temp: TempDir,
    capture: PathBuf,
    config: CodexConfig,
}

impl MockRuntime {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let capture = temp.path().join("capture.jsonl");
        fs::write(&capture, "").unwrap();
        let script =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mock_app_server.py");
        let mut config = CodexConfig {
            launch_args_override: Some(vec![
                OsString::from("uv"),
                OsString::from("run"),
                OsString::from("--no-project"),
                OsString::from("python"),
                script.into_os_string(),
            ]),
            cwd: Some(temp.path().into()),
            ..CodexConfig::default()
        };
        config.env.insert(
            "MOCK_CODEX_CAPTURE".into(),
            capture.clone().into_os_string(),
        );
        Self {
            _temp: temp,
            capture,
            config,
        }
    }

    fn messages(&self) -> Vec<Value> {
        fs::read_to_string(&self.capture)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn with_env(mut self, key: &str, value: &str) -> Self {
        self.config.env.insert(key.into(), value.into());
        self
    }
}

#[tokio::test]
async fn history_and_usage_are_independent_of_turns() {
    use codex_sdk_rs::HistoryMessage;
    let runtime = MockRuntime::new();
    let client = AsyncCodex::new(runtime.config.clone());
    let limits = client.rate_limits().await.unwrap();
    let snapshot = &limits.rate_limits_by_limit_id.unwrap()["codex"];
    assert_eq!(snapshot.extra["future"], true);
    assert!((snapshot.primary.as_ref().unwrap().used_percent - 37.0).abs() < f64::EPSILON);
    assert_eq!(
        snapshot.primary.as_ref().unwrap().window_duration_mins,
        Some(300)
    );
    assert!(snapshot.secondary.is_none());
    let thread = client.thread_start().await.unwrap();
    thread.inject_history(&[]).await.unwrap();
    thread
        .inject_history(&[
            HistoryMessage::User("before".into()),
            HistoryMessage::Assistant("done".into()),
        ])
        .await
        .unwrap();
    let messages = runtime.messages();
    let mut injections = messages
        .iter()
        .filter(|m| m["method"] == "thread/inject_items");
    assert_eq!(
        injections.next().unwrap()["params"],
        json!({"threadId":thread.id,"items":[
            {"type":"message","role":"user","content":[{"type":"input_text","text":"before"}]},
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"done"}]}
        ]})
    );
    assert!(injections.next().is_none());
    assert!(!messages.iter().any(|m| m["method"] == "turn/start"));
    client.close().await.unwrap();

    let runtime = MockRuntime::new().with_env("MOCK_NO_INJECT", "1");
    let client = AsyncCodex::new(runtime.config.clone());
    let thread = client.thread_start().await.unwrap();
    let failure = thread
        .inject_history(&[HistoryMessage::User("previous".into())])
        .await
        .unwrap_err();
    assert!(matches!(failure, Error::JsonRpc(error) if error.code == -32601));
    client.close().await.unwrap();
}

fn assert_async_wire_contract(messages: &[Value]) {
    let thread_start = messages
        .iter()
        .find(|message| message["method"] == "thread/start")
        .unwrap();
    assert_eq!(thread_start["params"]["approvalPolicy"], "on-request");
    assert_eq!(thread_start["params"]["approvalsReviewer"], "auto_review");
    assert_eq!(thread_start["params"]["sandbox"], "workspace-write");

    let turn_start = messages
        .iter()
        .find(|message| message["method"] == "turn/start")
        .unwrap();
    assert_eq!(turn_start["params"]["approvalPolicy"], "never");
    assert!(turn_start["params"].get("approvalsReviewer").is_none());
    assert_eq!(
        turn_start["params"]["sandboxPolicy"],
        serde_json::json!({"networkAccess": false, "type": "readOnly"})
    );
    assert_eq!(turn_start["params"]["input"][1]["type"], "localImage");

    let resume = messages
        .iter()
        .find(|message| message["method"] == "thread/resume")
        .unwrap();
    assert_eq!(resume["params"]["excludeTurns"], true);
    let fork = messages
        .iter()
        .find(|message| message["method"] == "thread/fork")
        .unwrap();
    assert_eq!(fork["params"]["excludeTurns"], false);
}

#[tokio::test]
async fn compaction_follows_the_right_turn_even_when_it_ends_before_the_reply() {
    let runtime = MockRuntime::new();
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    let thread = codex.thread_start().await.unwrap();
    let compact = bounded(thread.compact_turn()).await.unwrap();
    assert_eq!(compact.id, format!("compact-{}", thread.id));
    assert_eq!(
        bounded(compact.run()).await.unwrap().status,
        TurnStatus::Completed
    );
    codex.close().await.unwrap();
}

#[tokio::test]
async fn async_lifecycle_options_and_result_collection_match_python_sdk() {
    let runtime = MockRuntime::new();
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    assert_eq!(
        codex
            .metadata()
            .unwrap()
            .server_info
            .unwrap()
            .version
            .as_deref(),
        Some("0.153.4")
    );

    let thread = codex
        .thread_start_with(&ThreadStartOptions {
            approval_mode: ApprovalMode::AutoReview,
            model: Some("mock".into()),
            personality: Some(Personality::Pragmatic),
            sandbox: Some(Sandbox::WorkspaceWrite),
            thread_source: Some(ThreadSource::User),
            ..ThreadStartOptions::default()
        })
        .await
        .unwrap();
    let result = thread
        .run_with(
            vec![
                InputItem::text("hello"),
                InputItem::local_image("/tmp/image.png"),
                InputItem::skill("review", "/tmp/SKILL.md"),
            ],
            &TurnOptions {
                approval_mode: Some(ApprovalMode::DenyAll),
                effort: Some(ReasoningEffort::High),
                sandbox: Some(Sandbox::ReadOnly),
                ..TurnOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(result.status, TurnStatus::Completed);
    assert_eq!(result.final_response.as_deref(), Some("reply:hello"));
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.usage.unwrap().total.total_tokens, 9);

    thread.set_name("named").await.unwrap();
    thread.compact().await.unwrap();
    assert_eq!(
        thread
            .read_with_turns(true)
            .await
            .unwrap()
            .thread
            .turns
            .len(),
        1
    );
    assert_eq!(thread.read().await.unwrap().thread.turns, Vec::new());
    assert_eq!(codex.thread_list().await.unwrap().data.len(), 1);
    assert_eq!(codex.models().await.unwrap().data[0].id, "mock");
    codex.thread_archive(&thread.id).await.unwrap();
    assert_eq!(
        codex.thread_unarchive(&thread.id).await.unwrap().id,
        thread.id
    );
    assert_eq!(
        codex
            .thread_resume_with(
                &thread.id,
                &ThreadResumeOptions {
                    approval_mode: Some(ApprovalMode::DenyAll),
                    include_turns: Some(false),
                    ..ThreadResumeOptions::default()
                },
            )
            .await
            .unwrap()
            .id,
        thread.id
    );
    assert_ne!(
        codex
            .thread_fork_with(
                &thread.id,
                &ThreadForkOptions {
                    include_turns: Some(true),
                    sandbox: Some(Sandbox::FullAccess),
                    ..ThreadForkOptions::default()
                },
            )
            .await
            .unwrap()
            .id,
        thread.id
    );

    codex.close().await.unwrap();
    let messages = runtime.messages();
    assert_async_wire_contract(&messages);
}

#[test]
#[cfg(feature = "blocking")]
fn blocking_client_supports_streaming_controls_login_and_account() {
    let runtime = MockRuntime::new();
    let codex = Codex::new(runtime.config.clone()).unwrap();
    codex.login_api_key("sk-test").unwrap();
    assert!(matches!(
        codex.account().unwrap().account,
        Some(Account::ApiKey)
    ));

    let login = codex.login_chatgpt().unwrap();
    assert_eq!(login.auth_url(), "https://example.test/login");
    assert!(login.wait().unwrap().success);
    assert!(matches!(login.wait(), Err(Error::StreamConsumed)));
    let device = codex.login_chatgpt_device_code().unwrap();
    assert_eq!(device.user_code(), "ABCD-EFGH");
    assert!(device.wait().unwrap().success);

    let thread = codex.thread_start().unwrap();
    let turn = thread.turn("stream").unwrap();
    assert_eq!(turn.steer("more").unwrap().turn_id, turn.id());
    turn.interrupt().unwrap();
    let events = turn
        .stream()
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let deltas = events
        .iter()
        .filter_map(|event| match &event.payload {
            NotificationPayload::AgentMessageDelta(delta) => Some(delta.delta.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(deltas.concat(), "reply:stream");
    assert!(matches!(
        events.last().unwrap().payload,
        NotificationPayload::TurnCompleted(_)
    ));

    assert_eq!(
        thread.run("phase-less").unwrap().final_response.as_deref(),
        Some("legacy final")
    );
    assert_eq!(
        thread.run("empty").unwrap().final_response.as_deref(),
        Some("")
    );
    assert_eq!(thread.run("commentary").unwrap().final_response, None);

    codex.logout().unwrap();
    assert!(codex.account_with_refresh(false).unwrap().account.is_none());
    codex.close().unwrap();
}

#[test]
#[cfg(feature = "blocking")]
fn blocking_facade_covers_lifecycle_options_and_handle_accessors() {
    let runtime = MockRuntime::new();
    let codex = Codex::new(runtime.config.clone()).unwrap();
    assert_eq!(
        codex
            .metadata()
            .unwrap()
            .server_info
            .unwrap()
            .name
            .as_deref(),
        Some("codex-cli")
    );

    let browser = codex.login_chatgpt().unwrap();
    assert_eq!(browser.login_id(), "login-browser");
    assert_eq!(browser.auth_url(), "https://example.test/login");
    browser.cancel().unwrap();
    let device = codex.login_chatgpt_device_code().unwrap();
    assert_eq!(device.login_id(), "login-device");
    assert_eq!(device.verification_url(), "https://example.test/device");
    assert_eq!(device.user_code(), "ABCD-EFGH");
    device.cancel().unwrap();

    let thread = codex
        .thread_start_with(&ThreadStartOptions::default())
        .unwrap();
    assert_eq!(thread.id(), thread.id);
    thread.read().unwrap();
    assert_eq!(thread.read_with_turns(true).unwrap().thread.turns.len(), 1);
    thread.set_name("blocking").unwrap();
    thread.compact().unwrap();
    let compact = thread.compact_turn().unwrap();
    assert_eq!(compact.id(), format!("compact-{}", thread.id()));
    assert_eq!(compact.run().unwrap().status, TurnStatus::Completed);
    let limits = codex.rate_limits().unwrap();
    assert_eq!(limits.rate_limits.primary.unwrap().resets_at, Some(123_456));
    thread
        .inject_history(&[codex_sdk_rs::HistoryMessage::User("past".into())])
        .unwrap();
    assert_eq!(
        thread
            .run_with("with-options", &TurnOptions::default())
            .unwrap()
            .final_response
            .as_deref(),
        Some("reply:with-options")
    );
    let turn = thread
        .turn_with("handle-run", &TurnOptions::default())
        .unwrap();
    assert_eq!(turn.thread_id(), thread.id());
    assert_eq!(
        turn.run().unwrap().final_response.as_deref(),
        Some("reply:handle-run")
    );
    drop(thread.turn("drop-without-consuming").unwrap());

    assert_ne!(codex.thread_list().unwrap().data, Vec::new());
    assert_ne!(
        codex
            .thread_list_with(&ThreadListOptions::default())
            .unwrap()
            .data,
        Vec::new()
    );
    assert_eq!(codex.thread_resume(thread.id()).unwrap().id, thread.id);
    assert_eq!(
        codex
            .thread_resume_with(thread.id(), &ThreadResumeOptions::default())
            .unwrap()
            .id,
        thread.id
    );
    assert_ne!(codex.thread_fork(thread.id()).unwrap().id, thread.id);
    assert_ne!(
        codex
            .thread_fork_with(thread.id(), &ThreadForkOptions::default())
            .unwrap()
            .id,
        thread.id
    );
    codex.thread_archive(thread.id()).unwrap();
    assert_eq!(codex.thread_unarchive(thread.id()).unwrap().id, thread.id);
    assert_eq!(codex.models().unwrap().data[0].id, "mock");
    assert_eq!(
        codex.models_including_hidden(true).unwrap().data[0].id,
        "mock"
    );
    assert_eq!(codex.next_notification().unwrap().method, "warning");
    codex.close().unwrap();
    codex.close().unwrap();
}

#[tokio::test]
async fn lazy_initialization_is_concurrent_and_failures_leave_client_reusable() {
    let runtime = MockRuntime::new();
    let codex = AsyncCodex::new(runtime.config.clone());
    assert!(matches!(
        codex.metadata(),
        Err(Error::InvalidConfiguration(_))
    ));
    let (threads, models) = tokio::join!(codex.thread_list(), codex.models());
    assert_eq!(threads.unwrap().data, Vec::new());
    assert_eq!(models.unwrap().data[0].id, "mock");
    codex.close().await.unwrap();
    codex.close().await.unwrap();

    let failing_runtime = MockRuntime::new().with_env("MOCK_CODEX_INVALID_METADATA", "1");
    let failing = AsyncCodex::new(failing_runtime.config.clone());
    assert!(matches!(
        failing.start().await,
        Err(Error::InvalidResponse {
            method: "initialize",
            ..
        })
    ));
    assert!(failing.metadata().is_err());
    failing.close().await.unwrap();
}

#[tokio::test]
async fn protocol_errors_and_wrong_login_variants_are_typed() {
    let runtime = MockRuntime::new().with_env("MOCK_CODEX_MODEL_ERROR", "1");
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    assert!(matches!(
        codex.models().await,
        Err(Error::JsonRpc(error))
            if error.kind == codex_sdk_rs::JsonRpcErrorKind::InvalidParams
                && error.data == Some(serde_json::json!({"field":"includeHidden"}))
    ));
    codex.close().await.unwrap();

    let runtime = MockRuntime::new().with_env("MOCK_CODEX_WRONG_LOGIN_TYPE", "1");
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    assert!(matches!(
        codex.login_chatgpt().await,
        Err(Error::InvalidResponse {
            method: "account/login/start",
            ..
        })
    ));
    assert!(matches!(
        codex.login_chatgpt_device_code().await,
        Err(Error::InvalidResponse {
            method: "account/login/start",
            ..
        })
    ));
    codex.close().await.unwrap();
}

#[tokio::test]
async fn interleaved_turns_route_by_turn_id_and_streams_are_single_use() {
    let runtime = MockRuntime::new();
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    let first = codex.thread_start().await.unwrap();
    let second = codex.thread_start().await.unwrap();
    let first_turn = first.turn("one").await.unwrap();
    let second_turn = second.turn("two").await.unwrap();

    let (first_result, second_result) = tokio::join!(first_turn.run(), second_turn.run());
    assert_eq!(
        first_result.unwrap().final_response.as_deref(),
        Some("reply:one")
    );
    assert_eq!(
        second_result.unwrap().final_response.as_deref(),
        Some("reply:two")
    );
    assert!(matches!(first_turn.stream(), Err(Error::StreamConsumed)));
    codex.close().await.unwrap();
}

#[tokio::test]
async fn failures_and_server_approval_requests_are_handled() {
    let runtime = MockRuntime::new();
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    let thread = codex.thread_start().await.unwrap();

    assert!(matches!(
        thread.run("fail").await,
        Err(Error::TurnFailed(message)) if message == "mock failure"
    ));
    assert_eq!(
        thread
            .run("approval")
            .await
            .unwrap()
            .final_response
            .as_deref(),
        Some("reply:approval")
    );
    codex.close().await.unwrap();

    let approval = runtime
        .messages()
        .into_iter()
        .find(|message| message["id"] == "approval-2" && message.get("method").is_none())
        .unwrap();
    assert_eq!(approval["result"]["decision"], "accept");
}

#[tokio::test]
async fn approval_callback_errors_become_json_rpc_error_responses() {
    let mut runtime = MockRuntime::new();
    runtime.config.approval_handler = Arc::new(|_, _| {
        Err(Error::InvalidConfiguration(
            "approval handler rejected request".into(),
        ))
    });
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    let thread = codex.thread_start().await.unwrap();
    assert_eq!(
        thread
            .run("approval")
            .await
            .unwrap()
            .final_response
            .as_deref(),
        Some("reply:approval")
    );
    codex.close().await.unwrap();

    let response = runtime
        .messages()
        .into_iter()
        .find(|message| message["id"] == "approval-1" && message.get("method").is_none())
        .unwrap();
    assert_eq!(response["error"]["code"], -32603);
    assert!(
        response["error"]["message"]
            .as_str()
            .unwrap()
            .contains("approval handler rejected request")
    );
}

#[tokio::test]
async fn list_options_and_device_cancel_serialize_exactly() {
    let runtime = MockRuntime::new();
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    codex
        .thread_list_with(&ThreadListOptions {
            archived: Some(true),
            limit: Some(10),
            section_id: Some("section-1".into()),
            ..ThreadListOptions::default()
        })
        .await
        .unwrap();
    let device = codex.login_chatgpt_device_code().await.unwrap();
    assert_eq!(
        device.cancel().await.unwrap().status,
        codex_sdk_rs::CancelLoginAccountStatus::Canceled
    );
    codex.close().await.unwrap();

    let messages = runtime.messages();
    let list = messages
        .iter()
        .find(|message| message["method"] == "thread/list")
        .unwrap();
    assert_eq!(list["params"]["archived"], true);
    assert_eq!(list["params"]["limit"], 10);
    assert_eq!(list["params"]["sectionId"], "section-1");
}

#[tokio::test]
async fn external_messages_and_new_turn_options_serialize_exactly() {
    let runtime = MockRuntime::new();
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    let thread = codex.thread_start().await.unwrap();
    assert!(matches!(
        thread.turn(ExternalMessage::new("  ", "invalid")).await,
        Err(Error::InvalidConfiguration(message)) if message.contains("tool_name")
    ));
    let result = thread
        .run_with(
            ExternalMessage::new("notifications", "deployment failed").with_namespace("slack"),
            &TurnOptions {
                service_tier: Some("priority".into()),
                source: Some("automation".into()),
                turn_service_tier: Some("default".into()),
                ..TurnOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        result.final_response.as_deref(),
        Some("reply:deployment failed")
    );
    codex.close().await.unwrap();

    let turn = runtime
        .messages()
        .into_iter()
        .find(|message| message["method"] == "turn/start")
        .unwrap();
    assert_eq!(turn["params"]["input"], serde_json::json!([]));
    assert_eq!(
        turn["params"]["toolOutput"],
        serde_json::json!({
            "name": "notifications",
            "namespace": "slack",
            "output": "deployment failed"
        })
    );
    assert_eq!(turn["params"]["serviceTier"], "priority");
    assert_eq!(turn["params"]["serviceTierForTurn"], "default");
    assert_eq!(turn["params"]["turnTrigger"], "automation");
}

#[tokio::test]
async fn joining_an_active_turn_gives_each_handle_an_independent_stream() {
    let runtime = MockRuntime::new();
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    let thread = codex.thread_start().await.unwrap();
    let original = thread.turn("join-active").await.unwrap();
    let joined = thread
        .turn(ExternalMessage::new("notifications", "joined update"))
        .await
        .unwrap();
    assert_eq!(original.id, joined.id);

    let (first, second) = tokio::join!(original.run(), joined.run());
    let first = first.unwrap();
    let second = second.unwrap();
    assert_eq!(first.final_response.as_deref(), Some("reply:joined update"));
    assert_eq!(first.final_response, second.final_response);
    assert_eq!(first.items, second.items);
    assert_eq!(first.usage, second.usage);
    codex.close().await.unwrap();
}

#[tokio::test]
async fn new_options_reject_old_runtimes_before_sending() {
    let runtime = MockRuntime::new().with_env("MOCK_CODEX_VERSION", "0.149.0");
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    let thread = codex.thread_start().await.unwrap();

    assert!(matches!(
        thread.run(ExternalMessage::new("notifications", "update")).await,
        Err(Error::InvalidConfiguration(message)) if message.contains("0.151.0 or newer")
    ));
    assert!(matches!(
        codex
            .thread_resume_with(
                &thread.id,
                &ThreadResumeOptions {
                    include_turns: Some(false),
                    ..ThreadResumeOptions::default()
                },
            )
            .await,
        Err(Error::InvalidConfiguration(message)) if message.contains("excludeTurns")
    ));
    codex.close().await.unwrap();
    assert!(runtime.messages().iter().all(|message| {
        message["method"] != "turn/start" && message["method"] != "thread/resume"
    }));
}

#[tokio::test]
async fn login_links_and_codes_stay_out_of_errors_and_debug_output() {
    fn assert_hidden(text: &str) {
        for secret in ["example.test", "ABCD-EFGH", "12345678"] {
            assert!(!text.contains(secret), "{text}");
        }
    }

    let runtime = MockRuntime::new();
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    assert_hidden(&format!("{:?}", codex.login_chatgpt().await.unwrap()));
    assert_hidden(&format!(
        "{:?}",
        codex.login_chatgpt_device_code().await.unwrap()
    ));
    codex.close().await.unwrap();

    for mode in [
        "MOCK_CODEX_SWAPPED_LOGIN_TYPES",
        "MOCK_CODEX_NUMERIC_USER_CODE",
    ] {
        let runtime = MockRuntime::new().with_env(mode, "1");
        let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
        for error in [
            codex.login_chatgpt().await.unwrap_err(),
            codex.login_chatgpt_device_code().await.unwrap_err(),
        ] {
            assert_hidden(&format!("{error} {error:?}"));
        }
        codex.close().await.unwrap();
    }
}

#[test]
#[cfg(feature = "blocking")]
fn blocking_login_handles_hide_links_and_codes_in_debug_output() {
    let runtime = MockRuntime::new();
    let codex = Codex::new(runtime.config.clone()).unwrap();
    let browser = format!("{:?}", codex.login_chatgpt().unwrap());
    let device = format!("{:?}", codex.login_chatgpt_device_code().unwrap());
    for debug in [browser, device] {
        assert!(!debug.contains("example.test"), "{debug}");
        assert!(!debug.contains("ABCD-EFGH"), "{debug}");
    }
    codex.close().unwrap();
}

#[tokio::test]
async fn a_turn_completed_with_an_unknown_status_ends_the_stream() {
    let runtime = MockRuntime::new();
    let codex = AsyncCodex::connect(runtime.config.clone()).await.unwrap();
    let thread = codex.thread_start().await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(10), thread.run("future-status"))
        .await
        .expect("the turn never ended");
    assert!(matches!(result, Err(Error::MissingTurnCompletion)));
    codex.close().await.unwrap();
}

fn supervised_options() -> ThreadStartOptions {
    ThreadStartOptions {
        approval_mode: ApprovalMode::User,
        ..Default::default()
    }
}

fn untrusted_user_review() -> ApprovalMode {
    ApprovalMode::Custom {
        policy: AskForApproval::Preset(AskForApprovalValue::Untrusted),
        reviewer: ApprovalsReviewer::User,
    }
}

#[tokio::test]
async fn explicit_user_review_never_falls_back_to_auto_accept() {
    let runtime = MockRuntime::new();
    let codex = AsyncCodex::new(runtime.config.clone());
    for approval_mode in [ApprovalMode::User, untrusted_user_review()] {
        let options = ThreadStartOptions {
            approval_mode,
            ..Default::default()
        };
        assert!(matches!(
            codex.thread_start_with(&options).await,
            Err(Error::InvalidConfiguration(message)) if message.contains("with_async_approval_handler")
        ));
    }
    assert_eq!(runtime.messages().len(), 0);
}

#[tokio::test]
async fn explicit_policies_reach_start_resume_fork_and_turn() {
    let runtime = MockRuntime::new();
    let config = runtime
        .config
        .clone()
        .with_async_approval_handler(|_| async { Ok(ApprovalResponse::Decline) });
    let codex = AsyncCodex::connect(config).await.unwrap();
    let thread = codex
        .thread_start_with(&supervised_options())
        .await
        .unwrap();
    codex
        .thread_resume_with(
            &thread.id,
            &ThreadResumeOptions {
                approval_mode: Some(untrusted_user_review()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let granular = json!({"granular": {
        "sandbox_approval": true, "rules": true, "skill_approval": false,
        "request_permissions": true, "mcp_elicitations": true
    }});
    let fork = codex
        .thread_fork_with(
            &thread.id,
            &ThreadForkOptions {
                approval_mode: Some(ApprovalMode::Custom {
                    policy: AskForApproval::Granular(granular.clone()),
                    reviewer: ApprovalsReviewer::User,
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    fork.run_with(
        "hello",
        &TurnOptions {
            approval_mode: Some(ApprovalMode::User),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    codex.close().await.unwrap();
    let messages = runtime.messages();
    for (method, policy) in [
        ("thread/start", json!("on-request")),
        ("thread/resume", json!("untrusted")),
        ("thread/fork", granular),
        ("turn/start", json!("on-request")),
    ] {
        let message = messages.iter().find(|msg| msg["method"] == method).unwrap();
        assert_eq!(message["params"]["approvalPolicy"], policy);
        assert_eq!(message["params"]["approvalsReviewer"], "user");
    }
}

type Prompt = (
    ApprovalRequest,
    tokio::sync::oneshot::Sender<ApprovalResponse>,
);

async fn interactive_client(
    runtime: &MockRuntime,
) -> (AsyncCodex, tokio::sync::mpsc::UnboundedReceiver<Prompt>) {
    let (ui, prompts) = tokio::sync::mpsc::unbounded_channel();
    let mut config = runtime.config.clone();
    config.approval_handler = Arc::new(|_, _| panic!("the sync handler must not run"));
    let config = config.with_async_approval_handler(move |request| {
        let ui = ui.clone();
        async move {
            let (send, receive) = tokio::sync::oneshot::channel();
            ui.send((request, send)).unwrap();
            Ok(receive.await.unwrap_or(ApprovalResponse::Decline))
        }
    });
    (AsyncCodex::connect(config).await.unwrap(), prompts)
}

async fn bounded<F: Future>(future: F) -> F::Output {
    tokio::time::timeout(Duration::from_secs(10), future)
        .await
        .expect("waiting for an approval must not block other messages")
}

#[tokio::test]
async fn concurrent_prompts_can_be_answered_out_of_order_while_other_turns_stream() {
    let runtime = MockRuntime::new();
    let (codex, mut prompts) = interactive_client(&runtime).await;
    let thread = codex
        .thread_start_with(&supervised_options())
        .await
        .unwrap();
    let other = codex
        .thread_start_with(&supervised_options())
        .await
        .unwrap();
    let first = thread.turn("approval").await.unwrap();
    let (request, first_reply) = bounded(prompts.recv()).await.unwrap();
    let ApprovalRequest::Command(command) = request else {
        panic!()
    };
    assert_eq!(command.command.as_deref(), Some("true"));
    assert_eq!(command.turn_id, first.id);
    assert_eq!(command.thread_id, thread.id);

    let second = bounded(other.turn(format!(
        "request:{}",
        json!({
            "method": "item/fileChange/requestApproval",
            "params": {"itemId":"edit", "grantRoot":"/work", "futureField":42}
        })
    )))
    .await
    .unwrap();
    let (request, second_reply) = bounded(prompts.recv()).await.unwrap();
    let ApprovalRequest::FileChange(change) = request else {
        panic!()
    };
    assert_eq!(change.grant_root.as_deref(), Some("/work"));
    assert_eq!(change.extra["futureField"], 42);
    second_reply
        .send(ApprovalResponse::Decision(
            ApprovalDecision::AcceptForSession,
        ))
        .unwrap();
    assert_eq!(
        bounded(second.run()).await.unwrap().status,
        TurnStatus::Completed
    );
    assert_eq!(
        bounded(other.run("unrelated"))
            .await
            .unwrap()
            .final_response
            .as_deref(),
        Some("reply:unrelated")
    );
    first_reply.send(ApprovalResponse::Decline).unwrap();
    bounded(first.run()).await.unwrap();
    codex.close().await.unwrap();
    let replies: Vec<_> = runtime
        .messages()
        .into_iter()
        .filter(|message| message.get("result").is_some())
        .collect();
    assert_eq!(
        replies,
        vec![
            json!({"id":2,"result":{"decision":"acceptForSession"}}),
            json!({"id":"approval-1","result":{"decision":"decline"}})
        ]
    );
}

#[tokio::test]
async fn interrupt_and_close_drop_outstanding_prompts_without_late_replies() {
    let runtime = MockRuntime::new();
    let (codex, mut prompts) = interactive_client(&runtime).await;
    let thread = codex
        .thread_start_with(&supervised_options())
        .await
        .unwrap();
    let turn = thread.turn("approval").await.unwrap();
    let (_, mut reply) = bounded(prompts.recv()).await.unwrap();
    bounded(turn.interrupt()).await.unwrap();
    bounded(reply.closed()).await;
    assert_eq!(
        bounded(turn.run()).await.unwrap().status,
        TurnStatus::Interrupted
    );
    assert_eq!(codex.next_notification().await.unwrap().method, "warning");
    assert_eq!(
        bounded(codex.next_notification()).await.unwrap().method,
        "serverRequest/resolved"
    );

    let _outstanding = thread.turn("approval").await.unwrap();
    let (_, mut reply) = bounded(prompts.recv()).await.unwrap();
    bounded(codex.close()).await.unwrap();
    bounded(reply.closed()).await;
    assert!(
        runtime
            .messages()
            .iter()
            .all(|message| message.get("method").is_some())
    );
}

#[cfg(feature = "blocking")]
#[test]
fn blocking_client_uses_the_same_async_approval_handler() {
    let runtime = MockRuntime::new();
    let config = runtime
        .config
        .clone()
        .with_async_approval_handler(|_| async {
            Ok(ApprovalResponse::Decision(ApprovalDecision::Cancel))
        });
    let codex = Codex::new(config).unwrap();
    let thread = codex.thread_start_with(&supervised_options()).unwrap();
    thread.run("approval").unwrap();
    codex.close().unwrap();
    assert!(
        runtime
            .messages()
            .contains(&json!({"id":"approval-1","result":{"decision":"cancel"}}))
    );
}

#[tokio::test]
async fn typed_requests_preserve_wire_fields_and_encode_method_specific_results() {
    use codex_sdk_rs::{ElicitationAction, PermissionGrantScope, PermissionProfile};

    let runtime = MockRuntime::new();
    let config = runtime
        .config
        .clone()
        .with_async_approval_handler(|request| async {
            Ok(match request {
                ApprovalRequest::Permissions(request) => {
                    let paths = request.permissions.file_system.unwrap();
                    assert_eq!(paths["read"], json!(["/work"]));
                    ApprovalResponse::Permissions {
                        permissions: PermissionProfile {
                            network: request.permissions.network,
                            ..Default::default()
                        },
                        scope: PermissionGrantScope::Session,
                    }
                }
                ApprovalRequest::UserInput(request) => {
                    assert_eq!(request.is_blocking, Some(true));
                    let question = &request.questions[0];
                    let choice = &question.options.as_ref().unwrap()[0];
                    ApprovalResponse::UserInput(
                        [(question.id.clone(), vec![choice.label.clone()])].into(),
                    )
                }
                ApprovalRequest::Elicitation(request) => {
                    assert_eq!(request.turn_id, None);
                    assert_eq!(request.server_name, "test");
                    assert_eq!(request.requested_schema.unwrap()["type"], "object");
                    ApprovalResponse::Elicitation {
                        action: ElicitationAction::Accept,
                        content: Some(json!({"name":"Ada"})),
                        meta: request.meta,
                    }
                }
                ApprovalRequest::Other { method, params } if method == "future/request" => {
                    ApprovalResponse::Raw(json!({"echo":params["data"]}))
                }
                _ => ApprovalResponse::Decline,
            })
        });
    let codex = AsyncCodex::connect(config).await.unwrap();
    let thread = codex
        .thread_start_with(&supervised_options())
        .await
        .unwrap();
    let cases = [
        (
            "item/permissions/requestApproval",
            json!({
                "itemId":"p", "cwd":"/work", "permissions":{
                    "network":{"enabled":true}, "fileSystem":{"read":["/work"],"write":null}
                }
            }),
            json!({"permissions":{"network":{"enabled":true}},"scope":"session"}),
        ),
        (
            "item/tool/requestUserInput",
            json!({
                "itemId":"q", "isBlocking":true, "questions":[{"id":"lang","header":"Language",
                    "question":"Which?", "isSecret":false, "isOther":true,
                    "options":[{"label":"Rust","description":"Rust SDK"}]}]
            }),
            json!({"answers":{"lang":{"answers":["Rust"]}}}),
        ),
        (
            "mcpServer/elicitation/request",
            json!({
                "turnId":null, "serverName":"test", "mode":"form", "message":"Name?",
                "requestedSchema":{"type":"object"}, "_meta":{"future":true}
            }),
            json!({"action":"accept","content":{"name":"Ada"},"_meta":{"future":true}}),
        ),
        ("future/request", json!({"data":42}), json!({"echo":42})),
    ];
    for (method, params, expected) in cases {
        let prompt = json!({"method":method, "params":params, "id":method});
        bounded(thread.run(format!("request:{prompt}")))
            .await
            .unwrap();
        assert!(
            runtime
                .messages()
                .contains(&json!({"id":method,"result":expected}))
        );
    }
    codex.close().await.unwrap();
}

#[tokio::test]
async fn async_handler_failures_are_scoped_to_the_request() {
    for observe in [false, true] {
        check_approval_failures(observe).await;
    }
}

async fn check_approval_failures(observe: bool) {
    let runtime = MockRuntime::new();
    let config = runtime
        .config
        .clone()
        .with_async_approval_handler(|request| {
            if matches!(&request, ApprovalRequest::Other { method, .. } if method == "test/construct") {
                panic!("before future creation");
            }
            async move { match request {
                ApprovalRequest::Other { method, .. } if method == "test/panic" => panic!("test"),
                ApprovalRequest::Other { method, .. } if method == "test/error" => {
                    Err(Error::InvalidConfiguration("UI closed".into()))
                }
                _ => Ok(ApprovalResponse::Decline),
            }}
        });
    let codex = AsyncCodex::connect(config).await.unwrap();
    if observe {
        codex.observe(|_| {}).await.unwrap();
    }
    let thread = codex
        .thread_start_with(&supervised_options())
        .await
        .unwrap();
    for (method, code) in [
        ("test/construct", -32603),
        ("test/error", -32603),
        ("test/panic", -32603),
        ("item/fileChange/requestApproval", -32602),
        ("test/unsupported", -32601),
    ] {
        let prompt = json!({"method":method, "params":{}, "id":method});
        bounded(thread.run(format!("request:{prompt}")))
            .await
            .unwrap();
        let response = runtime
            .messages()
            .into_iter()
            .find(|msg| msg["id"] == method)
            .unwrap();
        assert_eq!(response["error"]["code"], code);
        assert!(response.get("result").is_none());
    }
    codex.close().await.unwrap();
}

#[tokio::test]
async fn observe_late_child_after_parent_stream_ends_and_unload_one_thread() {
    use codex_sdk_rs::ThreadUnsubscribeStatus;
    let runtime = MockRuntime::new();
    let client = AsyncCodex::new(runtime.config.clone());
    assert_eq!(client.process_id().await, None);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    client
        .observe(move |event| {
            let _ = tx.send(event.map(|e| {
                (
                    e.method.clone(),
                    e.thread_id().map(String::from),
                    e.turn_id().map(String::from),
                )
            }));
        })
        .await
        .unwrap();
    let pid = client.process_id().await.unwrap();
    assert!(client.observe(|_| {}).await.is_err());
    assert!(client.next_notification().await.is_err());
    let parent = client.thread_start().await.unwrap();
    let sibling = client.thread_start().await.unwrap();
    let response = bounded(parent.run("review")).await.unwrap();
    assert_eq!(response.status, TurnStatus::Completed);
    let response = client
        .steer_turn("child", "child-turn", "Focus on the tests")
        .await
        .unwrap();
    assert_eq!(response.turn_id, "child-turn");
    client.interrupt_turn("child", "child-turn").await.unwrap();
    assert_eq!(
        client.unsubscribe_thread(&parent.id).await.unwrap(),
        ThreadUnsubscribeStatus::Unsubscribed
    );
    assert_eq!(
        client.unsubscribe_thread("missing").await.unwrap(),
        ThreadUnsubscribeStatus::NotLoaded
    );
    assert_eq!(
        client.unsubscribe_thread("other").await.unwrap(),
        ThreadUnsubscribeStatus::NotSubscribed
    );
    assert!(client.unsubscribe_thread("future").await.is_err());
    assert_eq!(
        bounded(sibling.run("follow-up")).await.unwrap().status,
        TurnStatus::Completed
    );
    assert_eq!(client.process_id().await, Some(pid));
    client.close().await.unwrap();
    assert_eq!(client.process_id().await, None);
    let mut completed = vec![];
    let mut closed = vec![];
    while let Some((method, thread, turn)) = bounded(rx.recv()).await.unwrap() {
        if method == "turn/completed" {
            completed.push((thread.unwrap(), turn.unwrap()));
        } else if method == "thread/closed" {
            closed.push(thread.unwrap());
        }
    }
    assert_eq!(
        completed,
        vec![
            (parent.id.clone(), "turn-1".to_owned()),
            ("child".to_owned(), "child-turn".to_owned()),
            (sibling.id, "turn-2".to_owned())
        ]
    );
    assert_eq!(closed, vec![parent.id]);
    assert!(rx.try_recv().is_err());
    let input = runtime.messages();
    let steer = input.iter().find(|m| m["method"] == "turn/steer").unwrap();
    assert_eq!(steer["params"]["threadId"], "child");
    assert_eq!(steer["params"]["expectedTurnId"], "child-turn");
    assert_eq!(steer["params"]["input"][0]["text"], "Focus on the tests");
    let interrupt = input
        .iter()
        .find(|m| m["method"] == "turn/interrupt")
        .unwrap();
    assert_eq!(
        interrupt["params"],
        json!({"threadId":"child","turnId":"child-turn"})
    );
}

#[cfg(feature = "blocking")]
#[test]
fn blocking_observer_sees_closure_and_global_readers_keep_the_queue() {
    let runtime = MockRuntime::new();
    let codex = Codex::new(runtime.config.clone()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    codex
        .observe(move |n| {
            let _ = tx.send(n.map(|e| e.method.clone()));
        })
        .unwrap();
    assert!(codex.process_id().is_some());
    codex.interrupt_turn("child", "owned").unwrap();
    codex.unsubscribe_thread("child").unwrap();
    codex.close().unwrap();
    let mut events = vec![];
    while let Some(event) = rx.recv_timeout(Duration::from_secs(3)).unwrap() {
        if event != "warning" {
            events.push(event);
        }
    }
    assert_eq!(events, vec!["turn/completed", "thread/closed"]);
    let client = Codex::new(runtime.config.clone()).unwrap();
    client.unsubscribe_thread("child").unwrap();
    assert_eq!(client.next_notification().unwrap().method, "warning");
    assert_eq!(client.next_notification().unwrap().method, "thread/closed");
    assert!(client.observe(|_| {}).is_err());
    client.close().unwrap();
}

#[tokio::test]
async fn observer_sees_approval_registration_before_later_frames() {
    let runtime = MockRuntime::new();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let decisions = tx.clone();
    let (answer, wait) = tokio::sync::oneshot::channel();
    let wait = std::sync::Mutex::new(Some(wait));
    let config = runtime
        .config
        .clone()
        .with_async_approval_handler(move |_| {
            decisions.send("request").unwrap();
            let decision = wait.lock().unwrap().take().unwrap();
            async move { Ok(decision.await.unwrap()) }
        });
    let client = AsyncCodex::connect(config).await.unwrap();
    client
        .observe(move |event| {
            if event.is_some_and(|n| n.method == "test/after-request") {
                tx.send("marker").unwrap();
            }
        })
        .await
        .unwrap();
    let thread = client
        .thread_start_with(&supervised_options())
        .await
        .unwrap();
    let request = json!({"method":"item/commandExecution/requestApproval","id":"ordered",
        "params":{"command":"true","itemId":"command"}});
    let turn = tokio::spawn(async move { thread.run(format!("request:{request}")).await });
    assert_eq!(bounded(rx.recv()).await.unwrap(), "request");
    assert_eq!(bounded(rx.recv()).await.unwrap(), "marker");
    assert!(!turn.is_finished());
    answer.send(ApprovalResponse::Decline).unwrap();
    assert_eq!(
        bounded(turn).await.unwrap().unwrap().status,
        TurnStatus::Completed
    );
    client.close().await.unwrap();
}
