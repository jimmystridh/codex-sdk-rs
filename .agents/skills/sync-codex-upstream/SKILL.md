---
name: sync-codex-upstream
description: Update this Rust SDK port to a newer openai/codex sdk/python revision while preserving API and wire-protocol parity. Use when asked to sync, update, or compare the port with upstream; investigate a weekly upstream-drift failure; refresh the pinned Python SDK contract or Codex CLI version; or port new upstream types, methods, notifications, tests, and behavior.
---

# Sync Codex Upstream

Update the Rust implementation, tests, compatibility record, and pinned
contract as one verified change. Treat upstream Python behavior and tests as the
source of truth, while retaining the deliberate Rust adaptations documented in
`COMPATIBILITY.md`.

## Guardrails

- Work from the repository root and inspect `git status` before editing. Preserve
  unrelated changes.
- Read `COMPATIBILITY.md`, `CONTRIBUTING.md`, and
  `upstream/python-sdk-contract.json` before deciding how to port a change.
- Resolve the requested upstream ref to one full commit SHA and use that exact
  SHA throughout the update. Do not chase a moving `main` during implementation.
- Inspect the contract and source diffs before modifying the checked-in
  snapshot. A refreshed snapshot records completed compatibility; it does not
  prove it.
- Port public behavior, wire shapes, and documented types. Do not expose Python
  private implementation classes merely because they are importable.
- Implement async behavior first, then keep the blocking facade equivalent.
- Preserve unknown enum, item, and notification values losslessly where the
  current API does so.
- Do not commit, push, tag, publish, or create a release unless the user
  explicitly requests it.

## 1. Establish the delta

Read the current baseline revision and runtime version from
`upstream/python-sdk-contract.json`. Check the requested ref without changing
files:

```bash
uv run --no-project python scripts/sync_upstream.py --check --ref <target-ref>
```

If the contract matches, report that no public or tracked source/test/doc drift
was found and stop unless the user explicitly wants a repin.

Create a temporary sparse checkout of `openai/codex`, resolve `<target-ref>` to
its full SHA, fetch the existing baseline SHA, and inspect the complete diff
under `sdk/python`. Read changed upstream tests and documentation, not only the
generated contract diff. Use a candidate snapshot outside the repository when
useful:

```bash
uv run --no-project python scripts/sync_upstream.py \
  --write \
  --source <temporary-codex-checkout> \
  --snapshot <temporary-candidate-snapshot>
```

Classify every change before implementing it:

| Upstream signal | Rust implementation and coverage |
|---|---|
| Root exports, public classes, fields, enums | `src/lib.rs`, `src/types.rs`, `src/options.rs`; serialization and fallback tests |
| Client or handle methods | `src/async_client.rs`, then `src/blocking.rs`; public-facade integration tests |
| RPC method or parameter changes | Client/options code plus exact-message assertions in `tests/sdk_integration.rs` |
| Notifications or generated protocol changes | `src/types.rs`, `src/transport.rs`; routing, parsing, and forward-compatibility tests |
| Error or retry behavior | `src/error.rs` and the calling layer; typed error and retry tests |
| Initialization or launch behavior | `src/config.rs`, `src/transport.rs`; command and metadata tests |
| Python tests or docs only | Inspect the actual diff and port behavioral expectations or documentation as appropriate |
| Runtime package version | README/runtime notes, `COMPATIBILITY.md`, and the pinned CLI in `.github/workflows/ci.yml` |

## 2. Port behavior and tests

Add a regression test that fails for each changed behavior before or alongside
the implementation. Prefer the lowest meaningful layer, then cover the affected
public facade.

- Extend `tests/fixtures/mock_app_server.py` for new wire interactions.
- Assert exact JSON-RPC method names and parameter shapes in
  `tests/sdk_integration.rs`.
- Cover both async and blocking APIs when both are public.
- Mirror Python defaults, optionality, casing, and result/error semantics.
- Update typed notification handling and `KNOWN_NOTIFICATION_METHODS` together.
- Add dependencies only when the standard library and existing dependencies are
  insufficient.
- Update `MIGRATION.md` for user-visible API mapping changes and
  `COMPATIBILITY.md` for parity status or deliberate deviations.
- Record notable changes under `CHANGELOG.md`'s unreleased section when one is
  present.

Do not mechanically translate private Python architecture. Preserve idiomatic
Rust ownership, `Result` errors, option structs, async streams, and the existing
lossless fallbacks.

## 3. Pin the completed port

Only after implementation and regression coverage are complete, write the
snapshot using the resolved full SHA:

```bash
uv run --no-project python scripts/sync_upstream.py \
  --write \
  --ref <full-target-sha>
```

Update every associated pin in the same change:

- `src/lib.rs`: `UPSTREAM_PYTHON_SDK_COMMIT`
- `README.md`: baseline link, verification command, and runtime version
- `COMPATIBILITY.md`: baseline revision, runtime version, and capability status
- `upstream/README.md`: pinned verification example
- `.github/workflows/ci.yml`: contract-check SHA and pinned Codex CLI version
- `upstream/python-sdk-contract.json`: generated snapshot

Keep `.github/workflows/upstream-drift.yml` tracking `main`. Search for the old
SHA and old runtime version after editing so stale pins cannot survive unnoticed.

## 4. Verify

Run the entire deterministic gate:

```bash
uv run --no-project python scripts/sync_upstream.py --check --ref <full-target-sha>
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
cargo test --no-default-features
cargo llvm-cov --all-features --workspace --summary-only --fail-under-lines 98
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
cargo publish --dry-run --locked --allow-dirty
```

Run `actionlint` when a workflow changed. Run the live app-server smoke test
against the newly pinned CLI version:

```bash
make live-smoke
```

Run `make integration-test` when authentication is available and the task
authorizes a real model request. Otherwise state clearly that the authenticated
tier was not run. Never substitute a mocked test for this disclosure.

Review `git diff --check`, the complete diff, and package contents before
declaring the sync complete. If an upstream change cannot be ported, leave the
baseline pin unchanged and report the blocker rather than claiming parity.

## 5. Report

Report the old and new full upstream SHAs, old and new CLI versions, public API
and behavior changes, deliberate parity gaps, migration impact, and every check
run with its result. Distinguish deterministic subprocess integration, live
app-server smoke, and authenticated model testing.
