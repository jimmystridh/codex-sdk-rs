# Releasing

1. Update `CHANGELOG.md` and the version in `Cargo.toml`.
2. Run `make check`, `make test`, `make coverage`, and `make package`.
3. Commit the release and push `main`.
4. Create and push an annotated `v<version>` tag.

The tag workflow verifies that the tag matches `Cargo.toml`, publishes the
crate when that version is not already on crates.io, and creates the GitHub
release. Configure the repository secret `CARGO_REGISTRY_TOKEN` before the
first workflow-driven crates.io publication.
