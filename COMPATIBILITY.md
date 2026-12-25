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
| Server approval request handling | Implemented |
| JSON-RPC error mapping and overload retry | Implemented |
| Unknown notification and enum forward compatibility | Implemented |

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
