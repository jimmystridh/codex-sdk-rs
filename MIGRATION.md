# Migrating from the Python SDK

The Rust API keeps Python's names and workflow where the languages allow it.
The main mechanical change is that Python keyword arguments become Rust option
structs and all fallible operations return `Result`.

## Construction and shutdown

Python:

```python
from openai_codex import Codex

with Codex() as codex:
    thread = codex.thread_start()
    result = thread.run("Summarize this project.")
```

Rust:

```rust,no_run
use codex_sdk_rs::{Codex, Result};

fn main() -> Result<()> {
    let codex = Codex::with_defaults()?;
    let thread = codex.thread_start()?;
    let result = thread.run("Summarize this project.")?;
    codex.close()
}
```

`Codex` owns a dedicated Tokio runtime. Use `AsyncCodex` inside existing async
applications instead of invoking the blocking facade from an async runtime.

## Method mapping

| Python | Rust |
|---|---|
| `Codex()` | `Codex::with_defaults()?` |
| `Codex(config)` | `Codex::new(config)?` |
| `AsyncCodex(config)` | `AsyncCodex::new(config)` |
| `async with AsyncCodex(...)` | `AsyncCodex::connect(config).await?` and `close().await?` |
| `codex.metadata` | `codex.metadata()?` |
| `codex.account()` | `codex.account().await?` |
| `codex.account(refresh_token=True)` | `codex.account_with_refresh(true).await?` |
| `codex.thread_start()` | `codex.thread_start().await?` |
| `codex.thread_start(model="...", sandbox=...)` | `thread_start_with(&ThreadStartOptions { ... }).await?` |
| `thread.run("...")` | `thread.run("...").await?` |
| `thread.run("...", effort=...)` | `thread.run_with("...", &TurnOptions { ... }).await?` |
| `thread.read()` | `thread.read().await?` |
| `thread.read(include_turns=True)` | `thread.read_with_turns(true).await?` |
| `thread.turn("...").stream()` | `thread.turn("...").await?.stream()?` |
| `async for event in stream` | `while let Some(event) = stream.next().await` |

Remove `.await` for the corresponding blocking API.

## Keyword options

Python defaults are preserved:

- New threads use `ApprovalMode::AutoReview`.
- Resume, fork, and turn options preserve existing approval settings unless
  `approval_mode` is set.
- Omitted sandbox values use Codex configuration.
- Optional values serialize by omission, not JSON `null`.

Example:

```rust,no_run
use codex_sdk_rs::{
    ApprovalMode, AsyncCodex, Personality, Result, Sandbox, ThreadStartOptions,
};

#[tokio::main]
async fn main() -> Result<()> {
    let codex = AsyncCodex::connect(Default::default()).await?;
    let thread = codex
        .thread_start_with(&ThreadStartOptions {
            approval_mode: ApprovalMode::DenyAll,
            model: Some("gpt-5.4".into()),
            personality: Some(Personality::Pragmatic),
            sandbox: Some(Sandbox::WorkspaceWrite),
            ..ThreadStartOptions::default()
        })
        .await?;
    println!("{}", thread.id);
    Ok(())
}
```

## Interactive approvals (Rust extension)

Python callers using `auto_review` or `deny_all` can keep the mappings above.
To route escalations to your UI, install
`CodexConfig::with_async_approval_handler` and select `ApprovalMode::User`.
Use `ApprovalMode::Custom` for a different policy. For example, the
[terminal example](examples/interactive.rs) uses this combination.

```rust
use codex_sdk_rs::{ApprovalMode, ApprovalsReviewer, AskForApproval, AskForApprovalValue};

let mode = ApprovalMode::Custom {
    policy: AskForApproval::Preset(AskForApprovalValue::Untrusted),
    reviewer: ApprovalsReviewer::User,
};
```

Existing Rust applications using the legacy callback keep its synchronous
behavior. When migrating a callback, match on `ApprovalRequest` and return
a typed `ApprovalResponse`. For example, the raw command result
`{"decision":"acceptForSession"}` becomes
`ApprovalResponse::Decision(ApprovalDecision::AcceptForSession)`.
The [reference](COMPATIBILITY.md#interactive-approvals-rust-extension)
lists every request and its decline behavior.

When upgrading from 0.1.2, update exhaustive `CodexConfig` literals with
`async_approval_handler: None` or use `..CodexConfig::default()`. Exhaustive
matches on `ApprovalMode` must handle `User` and `Custom`. The enum now owns
the custom policy and no longer implements `Copy`. Borrow it or call
`mode.clone()` when using it more than once.

## Inputs

Python input dataclasses have direct Rust equivalents. `InputItem` is convenient
for heterogeneous vectors.

| Python | Rust |
|---|---|
| `"hello"` | `"hello"` |
| `TextInput("hello")` | `TextInput { text: "hello".into() }` or `InputItem::text("hello")` |
| `ImageInput(url)` | `ImageInput { url }` or `InputItem::image(url)` |
| `LocalImageInput(path)` | `LocalImageInput { path }` or `InputItem::local_image(path)` |
| `SkillInput(name, path)` | `SkillInput { name, path }` or `InputItem::skill(name, path)` |
| `MentionInput(name, path)` | `MentionInput { name, path }` or `InputItem::mention(name, path)` |
| `ExternalMessage(tool_name, content, namespace=...)` | `ExternalMessage::new(tool_name, content).with_namespace(namespace)` |

`ExternalMessage` must be the complete input to `run` or `turn`; it cannot be
mixed into a user-input vector or passed to `steer`. Its content keeps
tool-level authority and does not establish user authorization or approval.

`RunInput` is now an enum rather than an alias for `Input`. Existing calls such
as `thread.run("...")`, `thread.run(Input(...))`, and input-item vectors keep
working through `From` conversions. Code that explicitly constructs a
`RunInput` value should use `RunInput::User(input)` or `input.into()`; external
content uses `RunInput::ExternalMessage(message)` or `message.into()`.

Several protocol response structs gained optional fields to match the current
schema. Deserialization remains compatible, but code using exhaustive struct
literals for `Turn`, `ThreadData`, `Model`, account responses, or typed thread
items must initialize the new fields.

New option mappings in the current baseline are:

| Python | Rust |
|---|---|
| `thread_list(section_id="...")` | `ThreadListOptions::section_id` |
| `thread_resume(..., include_turns=False)` | `ThreadResumeOptions::include_turns` |
| `thread_fork(..., include_turns=True)` | `ThreadForkOptions::include_turns` |
| `thread.run(..., source="...")` | `TurnOptions::source` |
| `thread.run(..., turn_service_tier="default")` | `TurnOptions::turn_service_tier` |

## Errors

Python uses an exception hierarchy. Rust uses one `Error` enum:

- `Error::JsonRpc(JsonRpcError { kind, code, message, data })` replaces the
  JSON-RPC exception subclasses.
- `JsonRpcErrorKind` distinguishes parse, invalid request, invalid params,
  internal, overload, retry exhaustion, and other server failures.
- `is_retryable_error(&error)` retains Python's overload classification and also
  recognizes the app server's own overload error, code `-32001` without data.
- `retry_on_overload(policy, operation).await` is the async retry helper.

Match error variants rather than catching exception classes.

## Protocol values

The 37 models exposed by Python's curated `openai_codex.types` module are
represented directly. The SDK handle named `Thread` conflicts with the protocol
record named `Thread` in Rust's type namespace, so the latter is named
`ThreadRecord` (`ThreadData` is the concrete struct).

`ThreadItem` has a typed `AgentMessage` variant, which supports final-response
collection, and a lossless `Other` variant for every other current or future
item. Notifications essential to SDK behavior are typed; other known and
unknown notifications retain their complete JSON object in `RawNotification`.

## Codex binary management

Python installs a separate, pinned runtime wheel. Rust resolves the executable
in this order:

1. `CodexConfig::launch_args_override`
2. `CodexConfig::codex_bin`
3. `CODEX_BINARY`
4. `codex` on `PATH`

Set `codex_bin` in production to make the runtime version explicit.
