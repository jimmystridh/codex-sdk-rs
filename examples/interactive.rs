use std::io::{self, IsTerminal};

use codex_sdk_rs::{
    ApprovalDecision, ApprovalMode, ApprovalRequest, ApprovalResponse, ApprovalsReviewer,
    AskForApproval, AskForApprovalValue, AsyncCodex, CodexConfig, CommandApproval, Result, Sandbox,
    ThreadStartOptions,
};
use tokio::sync::{mpsc, oneshot};

type Prompt = (CommandApproval, oneshot::Sender<ApprovalResponse>);

fn ask_user(command: &CommandApproval) -> ApprovalResponse {
    let Some(text) = &command.command else {
        return ApprovalResponse::Decline;
    };
    if !io::stdin().is_terminal() || command.kind.as_deref().unwrap_or("command") != "command" {
        return ApprovalResponse::Decline;
    }

    eprintln!("Run {text:?}?");
    if let Some(cwd) = &command.cwd {
        eprintln!("Working directory {cwd:?}");
    }
    if let Some(reason) = &command.reason {
        eprintln!("Reason {reason:?}");
    }
    if let Some(network) = &command.network_approval_context {
        eprintln!(
            "Network access to {:?} over {:?}",
            network.host, network.protocol
        );
    }
    eprintln!("Type yes to allow this once. Any other answer declines.");
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer).is_ok() && answer.trim() == "yes" {
        ApprovalResponse::Decision(ApprovalDecision::Accept)
    } else {
        ApprovalResponse::Decline
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let Some(prompt) = std::env::args().nth(1) else {
        eprintln!("Run cargo run --example interactive -- 'Your task'");
        return Ok(());
    };

    let (ui, mut prompts) = mpsc::channel::<Prompt>(8);
    std::thread::spawn(move || {
        while let Some((command, reply)) = prompts.blocking_recv() {
            if !reply.is_closed() {
                let _ = reply.send(ask_user(&command));
            }
        }
    });

    let config = CodexConfig::default().with_async_approval_handler(move |request| {
        let ui = ui.clone();
        async move {
            let ApprovalRequest::Command(command) = request else {
                return Ok(ApprovalResponse::Decline);
            };
            let (reply, answer) = oneshot::channel();
            if ui.send((command, reply)).await.is_err() {
                return Ok(ApprovalResponse::Decline);
            }
            Ok(answer.await.unwrap_or(ApprovalResponse::Decline))
        }
    });
    let codex = AsyncCodex::connect(config).await?;
    let thread = codex
        .thread_start_with(&ThreadStartOptions {
            approval_mode: ApprovalMode::Custom {
                policy: AskForApproval::Preset(AskForApprovalValue::Untrusted),
                reviewer: ApprovalsReviewer::User,
            },
            sandbox: Some(Sandbox::ReadOnly),
            ephemeral: Some(true),
            ..ThreadStartOptions::default()
        })
        .await?;
    let result = thread.run(prompt).await;
    codex.close().await?;
    println!("{}", result?.final_response.unwrap_or_default());
    Ok(())
}
