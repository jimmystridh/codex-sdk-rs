# Changelog

All notable changes to this project are documented here. This project follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.2] - 2026-12-28

- Choose Plan or Default collaboration mode on each turn and read the resolved thread model.
- Steer an observed child turn by its thread ID and expected turn ID.

## [0.2.1] - 2026-12-28

### Added

- Observe notifications in wire order across threads, including child turns
  that finish after a parent stream closes. Both clients support targeted
  interruption, typed thread unsubscription and process ID inspection.

- Track compaction on idle threads with `compact_turn()` on both clients.
- Read account usage windows with `rate_limits()` and supply text history
  with `thread.inject_history()` on the async and blocking clients.

## [0.2.0] - 2026-12-26

### Added

- [Interactive approvals](COMPATIBILITY.md#interactive-approvals-rust-extension)
  as an opt-in Rust extension to the Python SDK. Both clients support
  `ApprovalMode::User`, explicit policies and reviewers, and concurrent typed
  handlers for commands, files, permissions, user questions and MCP elicitations.
- `AgentMessageThreadItem::file_environment`,
  `FunctionCallOutputThreadItem::is_steer` and `kind`, and
  `Turn::client_turn_id`, which newer Codex runtimes send.
- `FunctionCallOutputKind`.
- `PlanType::HcConsumption`, `PlanType::Law`, and `PlanType::Finserv`.

### Changed

- **Breaking:** exhaustive `CodexConfig` literals need `async_approval_handler`.
  `ApprovalMode` gains `User` and `Custom` and no longer implements `Copy`.
  Existing approval defaults and the synchronous callback are unchanged.
- **Breaking:** code that builds the updated thread items or turns field by field must set the
  new fields, and a `match` on every `PlanType` must handle the new plans.
- **Breaking:** the new fields and plans are no longer reported in `extra` and
  `PlanType::Unknown`.
- Updated the Python SDK compatibility baseline to Codex 0.180.0,
  `openai/codex@cc8ab2ea5654c15673ca3095fee461c88429a0c3`. The recommended CLI is
  still 0.153.4.

## [0.1.2] - 2026-12-25

### Fixed

- Recognize the app server's overload error, so that `retry_on_overload` retries
  it.
- Keep retry waits within `RetryPolicy::max_delay`, including jitter.
- Return `Error::TransportClosed` instead of waiting forever when a call starts
  after the connection has failed or an approval handler has panicked.
- Keep reading while a write is blocked, so that an approval reply and a large
  request cannot deadlock.
- Finish writing a request whose future is dropped, instead of leaving a partial
  line that corrupts the next request.
- Close the client without waiting for a blocked write, and close the runtime's
  stdin when the last handle is dropped without `close`.
- Keep draining stderr after output that is not valid UTF-8.
- End a turn stream on every `turn/completed`, including one with a status this
  version does not know.
- Release the events of turns that no handle follows, and keep a login or turn
  completion that arrives while its handle is being created.
- Leave login links, device codes, environment values, and config override values
  out of `Debug` output and login errors.

## [0.1.1] - 2026-12-02

### Added

- `ExternalMessage` for untrusted tool-authority turn input, including
  structured function-output content.
- History selection for thread resume/fork, thread-section filtering, per-turn
  service tiers, and turn source metadata.
- Independent event subscriptions for multiple handles attached to one turn.
- Typed current account, plan, thread, turn-lineage, error, and
  `functionCallOutput` fields from Codex CLI 0.153.4.

### Changed

- Updated the Python SDK compatibility baseline to
  `openai/codex@1396b2e0e72648cb63530dd2e968ee8dd8508da3` and the recommended CLI
  to 0.153.4.
- Expanded the known notification registry from 68 to 88 methods.

## [0.1.0] - 2026-07-31

### Added

- Initial async-first Rust port of the public OpenAI Codex Python SDK.
- Blocking facade for direct Python workflow migration.
- Concurrent JSON-RPC app-server transport with turn and login routing.
- Typed public protocol models with lossless forward-compatible fallbacks.
- Deterministic process-level tests, authenticated real-turn tests, and a 98%
  line-coverage gate.
- Weekly upstream contract drift detection and migration documentation.

[Unreleased]: https://github.com/jimmystridh/codex-sdk-rs/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/jimmystridh/codex-sdk-rs/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/jimmystridh/codex-sdk-rs/compare/v0.1.2...v0.2.0
[0.1.2]: https://github.com/jimmystridh/codex-sdk-rs/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/jimmystridh/codex-sdk-rs/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/jimmystridh/codex-sdk-rs/releases/tag/v0.1.0
