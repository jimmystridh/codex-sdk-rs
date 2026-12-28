# Compatibility

## Baseline

The compatibility baseline is the Python SDK under `sdk/python` at
`openai/codex@cc8ab2ea5654c15673ca3095fee461c88429a0c3`, the source of the
`rust-v0.180.0` release. That source still pins Codex CLI `0.153.4`.

The machine-readable snapshot in `upstream/python-sdk-contract.json` captures:

- public package and type exports;
- public class fields and method signatures;
- JSON-RPC method names;
- the generated notification registry;
- generated protocol bundle identity; and
- grouped hashes for source, tests, package metadata, and documentation.

## Public workflow coverage

| Python capability | Rust status |
|---|---|
| Sync and async clients | Implemented |
| Initialize metadata validation | Implemented |
| API key, browser, and device-code login | Implemented |
| Account read and logout | Implemented |
| Thread start, list, resume, fork, archive, unarchive | Implemented |
| Thread read, rename, and compact | Implemented |
| String, image, local image, skill, and mention inputs | Implemented |
| Untrusted external messages with tool authority | Implemented |
| Turn options and persistent approval/sandbox overrides | Implemented |
| Turn stream, steer, interrupt, and result collection | Implemented |
| Concurrent requests and per-turn routing | Implemented |
| Early notification buffering | Implemented |
| Multiple subscriptions to one active turn | Implemented |
| Default server approval replies | Implemented |
| JSON-RPC error mapping and overload retry | Implemented |
| Unknown notification and enum forward compatibility | Implemented |

## History and usage (Rust extensions)

Both clients expose `account/rateLimits/read` as `rate_limits()`. Thread
handles expose `thread/inject_items` as `inject_history()` for text user and
assistant messages. Both require support in the installed app server and
are outside the pinned Python contract. Neither method starts a turn.

On an idle thread, `thread.compact_turn()` starts compaction and returns a
turn handle for streaming, interruption or waiting with `run()`. The server
omits the turn ID from its acknowledgement, so avoid concurrent starts on
the same thread. This extension waits up to 30 seconds for `turn/started`.
The original `compact()` still returns after the acknowledgement.

## Notification routing

On each connection, choose one global consumer. Use `next_notification()`
for unclaimed events or install `observe()` once for all future notifications,
including events with thread and turn IDs. Combining the two returns a
configuration error. The observer sees frames before routing to ordinary turn
and login streams. It does not replay earlier events. A final `None` signals
transport shutdown.

The observer runs on the reader. In this mode the async approval handler
also constructs its future on the reader, in wire order, so it can register
the request before the next notification. Keep both callbacks short, avoid
re-entering the client, and put decision waits inside the future. Normal
withdrawal and cancellation behavior still applies.

Use `interrupt_turn(thread_id, turn_id)` to target a child with no local
turn handle. Before calling `unsubscribe_thread(thread_id)`, register a
listener for the matching `thread/closed` event. It can arrive before the
response. Wait for it on `ThreadUnsubscribeStatus::Unsubscribed`.
`NotLoaded` and `NotSubscribed` require no wait. Unknown statuses return
an error. Other subscriptions stay open. For diagnostics, `process_id()`
returns the connected server PID without launching a process.

## Interactive approvals (Rust extension)

The pinned Python [public approval modes](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/sdk/python/src/openai_codex/_approval_mode.py)
are `auto_review` and `deny_all`. Its [low-level client](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/sdk/python/src/openai_codex/client.py#L833-L894)
calls a synchronous callback on the reader thread. Rust exposes that behavior
through `CodexConfig::approval_handler`. The async handler, typed request and
response API, and explicit user and custom modes are Rust extensions over
[existing app-server methods](https://github.com/openai/codex/tree/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/app-server-protocol/schema/typescript/v2).
They are outside the pinned Python contract snapshot.

### Policy and reviewer

| Rust mode | Wire `approvalPolicy` | Wire `approvalsReviewer` | Python equivalent |
|---|---|---|---|
| `ApprovalMode::AutoReview` (new thread default) | `on-request` | `auto_review` | `auto_review` |
| `ApprovalMode::DenyAll` | `never` | omitted | `deny_all` |
| `ApprovalMode::User` | `on-request` | `user` | Rust extension |
| `ApprovalMode::Custom { policy, reviewer }` | supplied `AskForApproval` | supplied `ApprovalsReviewer` | Rust extension |

Set `approval_mode` on `ThreadStartOptions`, or use `Some(mode)` on
`ThreadResumeOptions`, `ThreadForkOptions` and `TurnOptions`. Omitting the
override leaves both fields out of the request. A turn override can persist
on the thread. Install the handler on each new client that resumes a thread
using human review, including when inheriting settings.

Explicitly selecting the user reviewer requires an async handler. Both clients
return `Error::InvalidConfiguration` before sending that operation if it is
missing. Installing a handler alone leaves the reviewer unchanged. The sandbox
is independent. For example, `DenyAll` prevents approval escalations and still
allows commands that already fit the sandbox.

### Answering requests

`CodexConfig::with_async_approval_handler` replaces the synchronous callback
for **all** server requests on that connection. Each invocation returns
`Result<ApprovalResponse>`. The following variants pair with the corresponding
`ApprovalRequest`. The transport associates each reply with its original
JSON-RPC ID. Use a separate reply channel for each prompt, even if several
prompts refer to the same turn or item.

| Request variant | Response variant | Meaning of `ApprovalResponse::Decline` |
|---|---|---|
| `Command`, `FileChange` | `Decision(Accept)`, `Decision(AcceptForSession)`, `Decision(Decline)` or `Decision(Cancel)` using `ApprovalDecision` | Decline this request |
| `Permissions` | `Permissions { permissions, scope }` with the approved subset and `PermissionGrantScope::Turn` or `Session` | Empty grant for this turn |
| `UserInput` | `UserInput` mapping question IDs to lists of answers | Empty answer map |
| `Elicitation` | `Elicitation { action, content, meta }` for MCP forms or URLs | Decline with null content and metadata |
| `Other { method, params }` | `Raw` with the exact result for a method you support | JSON-RPC method not found (`-32601`) |

Codex controls the scope of `AcceptForSession`. The SDK does not blanket-approve
later commands or file changes. For a file change, use the item ID to display
the matching diff from the turn stream. For user input, honor `is_secret`.
An MCP elicitation can have no turn ID. Extra request fields are available
through `extra`. Use `Raw` only when you need to supply the wire result yourself,
for example for a command policy amendment.

### Concurrency and errors

Both clients run async handlers on Tokio. Await input without blocking the
worker. Each handler runs independently, so prompts may finish out of order
and other turns can stream or interrupt. The SDK sets no prompt timeout.
Use an application deadline if needed. A `serverRequest/resolved` notification
cancels the matching outstanding handler and remains visible to the client.
Closing the transport drops pending handlers. A UI using the
[example reply channel](examples/interactive.rs) can watch `reply.closed()`
to dismiss a stale prompt.

Malformed parameters for a known request return `-32602`. A mismatched typed
reply, handler error or panic returns `-32603` for that request. An explicit
`Error::JsonRpc` preserves its code and data. A failed async handler never
falls back to the synchronous callback. The legacy callback still runs
inline and should return promptly. Its default accepts command and file
requests and returns an empty object for other methods.

## Deliberate Rust adaptations

- Python keyword arguments use `*Options` structs and `*_with` methods.
- Rust operations return `Result`; JSON-RPC subclasses become
  `JsonRpcErrorKind`.
- Async streams yield `Result<Notification>`.
- The protocol thread record is `ThreadRecord` because `Thread` names the SDK
  handle.
- Rust uses an externally managed Codex executable instead of shipping the
  Python runtime wheel.
- Python probes the experimental schema of an unversioned local checkout before
  using newer turn fields. Rust rejects those fields for an unversioned runtime;
  configure a versioned `CodexConfig::codex_bin` instead.
- JSON-RPC code `-32001` without data counts as overload. The app server sends
  it that way whenever a queue or limit is full, while Python looks for
  `server_overloaded` in the error data and never retries it.
- `RetryPolicy::max_delay` bounds each wait including jitter. Python adds jitter
  after applying the maximum.
- After the connection has failed, every call returns `Error::TransportClosed`.
  Python calls made after its reader thread has ended wait forever.
- One task writes to the app server, so an approval reply queued behind a large
  request does not stop the reader. Python's reader waits for the write lock.
- `Debug` output of `CodexConfig` shows the names of environment variables and
  config overrides without their values. `Debug` output of login handles and
  errors about login responses leave out links and codes.

## Private upstream internals

The compatibility target is the documented package surface, not importable
underscore modules. Python's private goal-operation coalescing and its
`CodexClient`/`AsyncCodexClient` implementation classes are not exposed as Rust
API. The public SDK at the pinned revision has no goal method.

Python's private generated bundle contains 1,219 protocol model classes. Rust
models every curated public type and all fields needed by the documented
workflow. Less common thread items and notification payloads use lossless JSON
fallbacks, which prevents weekly schema additions from becoming immediate
breaking changes.

## Runtime compatibility

The default integration suite uses a deterministic app-server executable and
validates the real newline-delimited JSON-RPC process boundary. Separate live
tests exercise initialization and model discovery, plus an opt-in authenticated
model turn that verifies final response, item, usage, and completion handling.
The upstream drift check prevents a changed Python contract from silently
passing as current compatibility.
