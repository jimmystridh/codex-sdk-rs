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
use openai_codex::{Codex, Result};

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
use openai_codex::{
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

## Errors

Python uses an exception hierarchy. Rust uses one `Error` enum:

- `Error::JsonRpc(JsonRpcError { kind, code, message, data })` replaces the
  JSON-RPC exception subclasses.
- `JsonRpcErrorKind` distinguishes parse, invalid request, invalid params,
  internal, overload, retry exhaustion, and other server failures.
- `is_retryable_error(&error)` retains Python's overload classification.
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
