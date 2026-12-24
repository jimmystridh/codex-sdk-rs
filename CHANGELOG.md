# Changelog

All notable changes to this project are documented here. This project follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed

- Recognize the app server's overload error, so that `retry_on_overload` retries
  it.
- Keep retry waits within `RetryPolicy::max_delay`, including jitter.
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

[Unreleased]: https://github.com/jimmystridh/codex-sdk-rs/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/jimmystridh/codex-sdk-rs/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/jimmystridh/codex-sdk-rs/releases/tag/v0.1.0
