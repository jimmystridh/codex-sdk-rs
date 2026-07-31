# Contributing

## Weekly upstream update

For agent-assisted maintenance, invoke the project skill at
`.agents/skills/sync-codex-upstream` (for example, `$sync-codex-upstream`). It
expands this checklist into a source-diff, porting, pinning, and verification
workflow.

1. Check current upstream:

   ```bash
   uv run --no-project python scripts/sync_upstream.py --check --ref main
   ```

2. Read the structured diff before changing the pinned snapshot. Public
   signatures, RPC methods, notification registrations, and grouped source/test
   hashes identify the affected Rust modules.

3. Fetch the upstream revision into a temporary checkout and port behavior and
   tests. Keep protocol additions forward-compatible; prefer typed fields for
   documented public values and lossless JSON fallbacks for private growth.

4. Refresh the contract only after the port is complete:

   ```bash
   uv run --no-project python scripts/sync_upstream.py --write --ref main
   ```

5. Update `UPSTREAM_PYTHON_SDK_COMMIT`, the compatibility baseline, runtime
   version notes, and any migration differences in the same change.

6. Run the full verification set:

   ```bash
   cargo fmt --all -- --check
   cargo clippy --all-targets --all-features -- -D warnings
   cargo test --all-features
   cargo test --no-default-features
   cargo llvm-cov --all-features --workspace --summary-only --fail-under-lines 98
   cargo doc --no-deps --all-features
   ```

7. Verify the new pinned source explicitly with `sync_upstream.py --check
   --ref <full SHA>`.

The scheduled `upstream-drift` workflow performs step 1 every week. It fails
with the contract diff when upstream changes, making drift visible without
automatically claiming compatibility before the Rust behavior is updated.

## Test design

Unit tests cover serialization, forward-compatible models, response
collection, error mapping, retry behavior, metadata validation, and command
resolution. Integration tests run both SDK facades against
`tests/fixtures/mock_app_server.py`, which is a process-level JSON-RPC peer.

Add a regression test at the lowest layer that demonstrates an upstream
behavior change, then cover the public facade affected by it.
