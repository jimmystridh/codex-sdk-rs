# OpenAI Codex SDK for Rust

[![CI](https://github.com/jimmystridh/codex-sdk-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/jimmystridh/codex-sdk-rs/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/codex-sdk-rs.svg)](https://crates.io/crates/codex-sdk-rs)
[![docs.rs](https://docs.rs/codex-sdk-rs/badge.svg)](https://docs.rs/codex-sdk-rs)

An async-first Rust port of the public
[`openai-codex` Python SDK](https://github.com/openai/codex/tree/main/sdk/python).
It starts `codex app-server` over stdio, speaks its typed JSON-RPC protocol,
routes concurrent turn streams by ID, and provides a blocking facade for direct
migration from Python.

This port currently tracks Codex 0.180.0, upstream commit
[`cc8ab2e`](https://github.com/openai/codex/commit/cc8ab2ea5654c15673ca3095fee461c88429a0c3).
It is not an official OpenAI Rust package.

## Installation

```bash
cargo add codex-sdk-rs
```

## Requirements

- Rust 1.85 or newer.
- A compatible `codex` executable on `PATH`, or an explicit
  `CodexConfig::codex_bin`.

The Python wheel pins and bundles Codex CLI `0.153.4`. Rust crates cannot bundle
that platform-specific executable in the same way, so production applications
should explicitly manage and pin the CLI version.

## Blocking quickstart

The default `blocking` feature provides the API closest to Python:

```rust,no_run
use codex_sdk_rs::{Codex, Result};

fn main() -> Result<()> {
    let codex = Codex::with_defaults()?;
    let thread = codex.thread_start()?;
    let result = thread.run("Explain this repository in three bullets.")?;
    println!("{}", result.final_response.unwrap_or_default());
    codex.close()
}
```

## Async quickstart

```rust,no_run
use codex_sdk_rs::{AsyncCodex, Result};

#[tokio::main]
async fn main() -> Result<()> {
    let codex = AsyncCodex::connect(Default::default()).await?;
    let thread = codex.thread_start().await?;
    let result = thread.run("Explain this repository in three bullets.").await?;
    println!("{}", result.final_response.unwrap_or_default());
    codex.close().await
}
```

Disable the blocking facade for async-only applications:

```toml
[dependencies]
codex-sdk-rs = { version = "0.2", default-features = false }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
tokio-stream = "0.1"
```

## Inputs and options

Plain strings are shorthand for text input. Mixed inputs use `InputItem`:

```rust,no_run
use codex_sdk_rs::{
    AsyncCodex, InputItem, ReasoningEffort, Result, Sandbox, TurnOptions,
};

#[tokio::main]
async fn main() -> Result<()> {
    let codex = AsyncCodex::connect(Default::default()).await?;
    let thread = codex.thread_start().await?;
    let result = thread
        .run_with(
            vec![
                InputItem::text("Describe this image."),
                InputItem::local_image("/absolute/path/image.png"),
            ],
            &TurnOptions {
                effort: Some(ReasoningEffort::High),
                sandbox: Some(Sandbox::ReadOnly),
                ..TurnOptions::default()
            },
        )
        .await?;
    println!("{:?}", result.status);
    Ok(())
}
```

Python keyword arguments map to Rust option structs:

- `thread_start(...)` → `thread_start_with(&ThreadStartOptions { ... })`
- `thread_list(...)` → `thread_list_with(&ThreadListOptions { ... })`
- `thread_resume(...)` → `thread_resume_with(..., &ThreadResumeOptions { ... })`
- `thread_fork(...)` → `thread_fork_with(..., &ThreadForkOptions { ... })`
- `thread.run(...)` / `thread.turn(...)` → `run_with` / `turn_with`

Untrusted content from another agent, tool, or application uses
`ExternalMessage`. It is sent with tool-level authority rather than as user
input:

```rust,no_run
use codex_sdk_rs::{ExternalMessage, Result, Thread, TurnOptions};

fn process_notification(thread: &Thread) -> Result<()> {
    thread.run_with(
        ExternalMessage::new("notifications", "Staging health check failed.")
            .with_namespace("slack"),
        &TurnOptions {
            source: Some("slack_notification".into()),
            turn_service_tier: Some("default".into()),
            ..TurnOptions::default()
        },
    )?;
    Ok(())
}
```

Use `TurnOptions::collaboration_mode` to select `CollaborationMode::Plan(settings)`
or explicitly return to `CollaborationMode::Default(settings)` on a later turn.
`CollaborationSettings` takes a model slug and optional reasoning effort.
The server may report the effective model on open via `AsyncThread::model`
or `Thread::model()`. Sandbox and approval policies remain independent.
Omitting the mode preserves existing wire behavior.

`ThreadResumeOptions::include_turns` and `ThreadForkOptions::include_turns`
control response history hydration. These fields, `ExternalMessage`,
`TurnOptions::source`, and `TurnOptions::turn_service_tier` require Codex CLI
0.151.0 or newer; the SDK rejects them before sending when metadata reports an
older or unversioned runtime.

## Streaming and controls

`turn()` returns a handle that can be steered, interrupted, streamed, or
collected:

```rust,no_run
use codex_sdk_rs::{AsyncCodex, NotificationPayload, Result};
use tokio_stream::StreamExt;

#[tokio::main]
async fn main() -> Result<()> {
    let codex = AsyncCodex::connect(Default::default()).await?;
    let thread = codex.thread_start().await?;
    let turn = thread.turn("Work incrementally.").await?;
    let mut events = turn.stream()?;

    while let Some(event) = events.next().await {
        if let NotificationPayload::AgentMessageDelta(delta) = event?.payload {
            print!("{}", delta.delta);
        }
    }
    Ok(())
}
```

Each turn handle has one consumable stream. Multiple handles attached to the
same active turn receive independent event streams from their attachment
points, while separate turns remain routed independently.

## History and usage (Rust extensions)

`client.rate_limits()` reads the signed-in account's primary, secondary and
per-limit usage windows. A missing window means no estimate is available.
`thread.inject_history(&[HistoryMessage::User(text), HistoryMessage::Assistant(reply)])`
inserts prior messages in order without starting a model turn. Both methods
support blocking and async clients (add `.await` for async). Only pass history
the receiving account is allowed to see. If the server replies with JSON-RPC
error `-32601`, the method is unavailable. A dropped connection can leave
delivery uncertain. Verify it before retrying.

On an idle thread, `thread.compact_turn()` starts compaction and returns a
turn handle for streaming, interruption or waiting with `run()`. The server
omits the turn ID from its acknowledgement, so avoid concurrent starts on
the same thread. This extension waits up to 30 seconds for `turn/started`.
The original `compact()` still returns after the acknowledgement.

## Background turns

A parent turn can finish before its children. Call `observe` on either client
before starting work to receive subsequent notifications in wire order, even
after a turn stream ends. The callback receives `None` when the transport
closes. Forward events to your own queue and return immediately. See
[notification routing](COMPATIBILITY.md#notification-routing) for approval
ordering and how to release one thread on a shared server.

## Interactive approvals (Rust extension)

The default follows the pinned Python SDK. New threads use Codex auto review.
If a command or file approval still reaches the client, the default synchronous
callback **accepts it**. For human review, install an async handler and set
`ApprovalMode::User`. These are separate choices. The handler answers incoming
requests, while the mode tells Codex who should review escalations.

Try the [terminal example](examples/interactive.rs) from this checkout with a
signed-in Codex CLI. It starts an ephemeral read-only thread with the
`untrusted` policy and asks before approving a command. It declines other
requests. Codex decides which commands need a prompt.

```bash
cargo run --example interactive -- 'Run the project test suite and summarize the result.'
```

For an application with a UI, give each prompt its own reply channel. This
example returns the client and a receiver for the UI task. Run that task
concurrently with the turn. Dropping the reply sender declines the request.

```rust,no_run
use codex_sdk_rs::{
    ApprovalMode, ApprovalRequest, ApprovalResponse, AsyncCodex, CodexConfig,
    Result, ThreadStartOptions,
};
use tokio::sync::{mpsc, oneshot};

type Prompt = (ApprovalRequest, oneshot::Sender<ApprovalResponse>);

async fn connect() -> Result<(AsyncCodex, mpsc::Receiver<Prompt>)> {
    let (ui, prompts) = mpsc::channel(8);
    let config = CodexConfig::default().with_async_approval_handler(move |request| {
        let ui = ui.clone();
        async move {
            let (reply, answer) = oneshot::channel();
            if ui.send((request, reply)).await.is_err() {
                return Ok(ApprovalResponse::Decline);
            }
            Ok(answer.await.unwrap_or(ApprovalResponse::Decline))
        }
    });
    Ok((AsyncCodex::connect(config).await?, prompts))
}

async fn start(client: &AsyncCodex) -> Result<codex_sdk_rs::AsyncThread> {
    client.thread_start_with(&ThreadStartOptions {
        approval_mode: ApprovalMode::User,
        ..Default::default()
    }).await
}
```

Use the same handler on the blocking client with `Codex::new(config)`. Keep
the UI on a separate thread if the caller blocks on `run()`. The
[approval reference](COMPATIBILITY.md#interactive-approvals-rust-extension)
covers decisions, permission scopes, user questions, MCP forms and cancellation.
See [migration notes](MIGRATION.md#interactive-approvals-rust-extension) for
changes to existing Rust code.

## Documentation

- [Python-to-Rust migration guide](MIGRATION.md)
- [Compatibility and deliberate deviations](COMPATIBILITY.md)
- [Weekly upstream update process](CONTRIBUTING.md)
- [Testing tiers and authenticated integration tests](TESTING.md)
- [Release process](RELEASING.md)
- [Changelog](CHANGELOG.md)
- [Machine-readable upstream contract](upstream/python-sdk-contract.json)

## Verification

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
cargo test --no-default-features
cargo llvm-cov --all-features --workspace --summary-only --fail-under-lines 98
cargo doc --no-deps --all-features
uv run --no-project python scripts/sync_upstream.py \
  --check \
  --ref cc8ab2ea5654c15673ca3095fee461c88429a0c3
```

The instrumented suite covers more than 98% of executable source lines and
enforces that floor in CI. It exercises the complete public workflow against a
deterministic app-server process: initialization, lifecycle RPCs, exact wire
options, inputs, login, approvals, routing, concurrent streams, controls,
result collection, errors, retry classification, and both sync/async facades.
An opt-in authenticated test additionally runs a real model turn through the
installed Codex CLI; see `TESTING.md`.
