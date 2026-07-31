.PHONY: build check clippy coverage doc fmt fmt-check integration-test live-smoke package test

build:
	cargo build --all-features

test:
	cargo test --all-features
	cargo test --no-default-features

live-smoke:
	cargo test --test real_app_server -- --ignored installed_codex_initializes_and_lists_models

integration-test:
	cargo test --features integration-tests --test real_app_server -- --ignored installed_codex_runs_an_authenticated_turn_end_to_end --test-threads=1 --nocapture

coverage:
	cargo llvm-cov --all-features --workspace --summary-only --fail-under-lines 98

check: fmt-check clippy doc

fmt:
	cargo fmt --all

fmt-check:
	cargo fmt --all -- --check

clippy:
	cargo clippy --all-targets --all-features -- -D warnings

doc:
	RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features

package:
	cargo package
