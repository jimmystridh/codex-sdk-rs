# Testing

The project has three integration tiers. Only the authenticated tier makes a
model request.

## Deterministic process integration

The default suite launches `tests/fixtures/mock_app_server.py` as a real child
process and communicates over newline-delimited JSON-RPC stdio. It covers both
facades, concurrent routing, early events, lifecycle operations, authentication
flows, approvals, errors, malformed responses, and exact option serialization.

The Rust approval extension has process tests for concurrent decisions,
unrelated turn progress, interruption, cancellation on close, method-specific
replies and handler failures. Run them with
`cargo test --all-features --test sdk_integration`. They require no account.

```bash
cargo test --all-features
```

## Live app-server smoke test

This uses the installed `codex` executable and verifies the real initialize and
model-list protocol without making a model request:

```bash
cargo test --test real_app_server -- --ignored installed_codex_initializes_and_lists_models
```

## Authenticated end-to-end turn

This test starts an ephemeral read-only thread and makes one minimal model
request. It verifies completion status, exact final text, returned items, and
token usage. Authenticate with `codex login` or provide `OPENAI_API_KEY`.

```bash
cargo test \
  --features integration-tests \
  --test real_app_server \
  -- --ignored installed_codex_runs_an_authenticated_turn_end_to_end \
  --test-threads=1 --nocapture
```

CI runs the authenticated tier on pushes to `main` when the repository secret
`OPENAI_API_KEY` is configured. It otherwise reports a deliberate skip.

## Complete local verification

```bash
make check
make test
make coverage
make live-smoke
make integration-test
make package
```
