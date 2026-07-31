# Upstream contract

`python-sdk-contract.json` is a machine-readable snapshot of the public Python
SDK contract and its source/test hashes. It is pinned to the revision exposed as
`openai_codex::UPSTREAM_PYTHON_SDK_COMMIT`.

Verify the pinned source:

```bash
uv run --no-project python scripts/sync_upstream.py \
  --check \
  --ref f0c30e528a54bdf0fa9a4d52ff74b34383434811
```

Check the current upstream `main` branch for weekly drift:

```bash
uv run --no-project python scripts/sync_upstream.py --check --ref main
```

After reviewing and porting a change, refresh the snapshot with `--write`, run
the complete verification suite, and update the pinned commit constant and
compatibility documentation in the same change.
