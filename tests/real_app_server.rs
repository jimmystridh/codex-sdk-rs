use codex_sdk_rs::{AsyncCodex, CodexConfig};

#[cfg(feature = "integration-tests")]
use codex_sdk_rs::{ApprovalMode, Sandbox, ThreadStartOptions, TurnStatus};
#[cfg(feature = "integration-tests")]
use std::time::Duration;

#[tokio::test]
#[ignore = "requires an installed codex executable"]
async fn installed_codex_initializes_and_lists_models() {
    let codex = AsyncCodex::connect(CodexConfig::default()).await.unwrap();
    let metadata = codex.metadata().unwrap();
    let server = metadata.server_info.unwrap();
    assert!(server.name.is_some());
    assert!(server.version.is_some());
    assert_ne!(codex.models().await.unwrap().data, Vec::new());
    codex.close().await.unwrap();
}

#[cfg(feature = "integration-tests")]
#[tokio::test]
#[ignore = "makes an authenticated model request"]
async fn installed_codex_runs_an_authenticated_turn_end_to_end() {
    let codex = AsyncCodex::connect(CodexConfig::default()).await.unwrap();
    if let Ok(api_key) = std::env::var("OPENAI_API_KEY") {
        if !api_key.is_empty() {
            codex.login_api_key(api_key).await.unwrap();
        }
    }
    assert!(
        codex.account().await.unwrap().account.is_some(),
        "Codex must be authenticated before running real integration tests"
    );
    let models = codex.models().await.unwrap().data;
    let model = models
        .iter()
        .find(|model| model.is_default && !model.hidden)
        .or_else(|| models.iter().find(|model| !model.hidden))
        .expect("Codex must advertise at least one visible model")
        .model
        .clone();

    let thread = codex
        .thread_start_with(&ThreadStartOptions {
            approval_mode: ApprovalMode::DenyAll,
            ephemeral: Some(true),
            model: Some(model),
            sandbox: Some(Sandbox::ReadOnly),
            ..ThreadStartOptions::default()
        })
        .await
        .unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(180),
        thread.run("Reply with exactly CODEX_RUST_SDK_E2E_OK and no other text."),
    )
    .await
    .expect("real Codex turn timed out")
    .unwrap();

    assert_eq!(result.status, TurnStatus::Completed);
    assert_eq!(
        result.final_response.as_deref().map(str::trim),
        Some("CODEX_RUST_SDK_E2E_OK")
    );
    assert_ne!(result.items, Vec::new());
    assert!(result.usage.is_some());
    codex.close().await.unwrap();
}
