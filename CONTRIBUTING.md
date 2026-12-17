# Contributing to `gcloud-rs`

We welcome contributions! Every command or feature added to `gcloud-rs` follows our **parity-first workflow**.

## Development Setup

### Using Nix

```bash
nix develop
cargo test --workspace
cargo build --release --workspace
```

### Without Nix

Ensure you have Rust 1.85+ (edition 2024), `cargo`, and `gcloud` (Python Google Cloud SDK) on `PATH`:

```bash
cargo test --workspace
cargo build --release --workspace
```

## Adding or Improving a Command

1. **Add a parity test case first** in `parity/suites/*.toml`:
   ```toml
   [[cases]]
   name = "my_new_command"
   args = ["compute", "disks", "list"]
   seed_project = "demo-proj"
   use_token_file = true
   ```
2. **Add seeded mock state** (if needed) in `crates/gcloud-mock-internet/src/state.rs`.
3. **Run the parity harness** to observe Python `gcloud`'s exact wire bytes and output:
   ```bash
   ./target/release/gcloud-parity --filter my_new_command
   ```
4. **Implement or tune the Rust command** in `crates/gcloud-commands/` (for imperative commands) or `crates/gcloud-declarative/` (for YAML-driven commands).
5. **Verify 100% pass rate, clippy, and formatting**:
   ```bash
   cargo fmt --check
   cargo clippy --workspace --all-targets
   cargo test --workspace
   ./target/release/gcloud-parity --rs-iters 5
   ```

## Updating for a New `google-cloud-sdk` Release

```bash
./target/release/gcloud-sdk-compiler compile \
  --sdk-root /path/to/new/google-cloud-sdk \
  --out registry/compiled/gcloud-registry.bin.zst \
  --summary registry/compiled/summary.json
```
