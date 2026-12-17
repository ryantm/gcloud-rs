# gcloud-rs

**A high-performance Rust rewrite of the Google Cloud CLI (`gcloud`) with a deterministic Mock GCloud Internet and byte-for-byte wire-level differential parity verification against upstream Python `gcloud`.**

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)

---

## Why `gcloud-rs`?

Upstream Python `gcloud` pays a 330 ms–620 ms Python interpreter and module-import tax on **every single invocation** — even for trivial commands like `gcloud config get-value project` or `gcloud auth print-access-token`. In CI/CD pipelines, shell prompts, Terraform/Kubernetes hooks, and developer workflows that invoke `gcloud` dozens of times per minute, this startup latency dominates wall-clock time.

`gcloud-rs` compiles the entire upstream `google-cloud-sdk` surface (**210 Google Cloud APIs**, **427 API versions**, **23,560 API methods**, **4,612 collections**, **3,373 declarative YAML commands**, **7,919 total commands**, and **1,908 command groups** from SDK `594.0.0`) into an O(1) sharded binary registry embedded directly into a single native Rust executable — paired with hand-tuned native Rust implementations of core & imperative command groups.

### Measured Benchmarks & Byte-for-Byte Parity (`google-cloud-sdk 594.0.0`)

Every single test below runs **both** upstream Python `gcloud` and `gcloud-rs` side-by-side against our local TLS MITM **Mock GCloud Internet** (`gcloud-mock-internet`) and verifies:
1. **Exit code** exact match
2. **Stdout & Stderr** byte-for-byte match
3. **Config files on disk** (`~/.config/gcloud/configurations/*`, `active_config`) exact match
4. **Raw decrypted HTTP/1.1 wire traffic** (CONNECT tunnel frame, request line, exact header names/casing/ordering, exact query encoding, exact JSON body bytes) **byte-for-byte match** (normalizing only the per-invocation random UUID `invocation-id/<32hex>`).

| Metric | Result |
|---|---|
| **Parity Pass Rate** | **81 / 81 (100.0%)** |
| **Wire Byte-for-Byte Exact** | **69 / 69 HTTPS commands (100.0%)** |
| **Median Python `gcloud` latency** | **407.09 ms** |
| **Median `gcloud-rs` latency** | **4.16 ms** (local commands: **0.99–1.35 ms**) |
| **Mean Speedup** | **132.5x** |
| **Max Speedup** | **383.4x** (`auth print-access-token`, `config get-value`, `config configurations list`) |
| **Declarative YAML Commands (zero hand-coded Rust)** | **~4.6 ms** (**83x–86x** faster, 100% wire byte-exact) |

See the full per-command table in [parity/PARITY_REPORT.md](parity/PARITY_REPORT.md).

---

## Architecture Overview

```
crates/
├── gcloud-core/           # Config INI/properties, CLOUDSDK_* env precedence, flags, UA, errors
├── gcloud-auth/           # SQLite credentials.db & access_tokens.db compat, ADC, RS256 JWT, OAuth2
├── gcloud-http/           # Custom wire-exact HTTP/1.1 + rustls TLS + HTTP CONNECT proxy + gzip/chunked
├── gcloud-format/         # Full gcloud formatting, projections, transforms, filtering, sorting, flattening
├── gcloud-registry/       # O(1) sharded binary archive for all 210 APIs & 7,919 commands (1.77 MiB)
├── gcloud-declarative/    # Generic runtime executing all 3,373 declarative YAML commands (~0.1ms lookup)
├── gcloud-commands/       # Native O(1) Rust command groups (config, auth, projects, compute, storage, iam, ...)
├── gcloud-cli/            # `gcloud` and `gcloud-rs` binaries (sub-millisecond startup)
├── gcloud-sdk-compiler/   # Compiles any upstream `google-cloud-sdk` tree + diffs SDK versions
├── gcloud-mock-internet/  # Deterministic Mock GCloud Internet (local Root CA + dynamic SNI TLS + MITM recorder)
└── gcloud-parity/         # Byte-for-byte differential parity & benchmark harness
```

For full technical details see [ARCHITECTURE.md](ARCHITECTURE.md) and [METHODOLOGY.md](METHODOLOGY.md).

---

## Quick Start

### Build with Nix (recommended)

```bash
nix develop
cargo build --release --workspace
./target/release/gcloud-rs --version
./target/release/gcloud-rs config list
```

### Build with Cargo

```bash
cargo build --release --workspace
```

Both `target/release/gcloud-rs` and drop-in `target/release/gcloud` binaries are produced.

### Run the Byte-for-Byte Parity & Benchmark Harness

Requires both `gcloud` (Python Google Cloud SDK) and the compiled `gcloud-rs` binary:

```bash
./target/release/gcloud-parity --rs-iters 5 \
  --report-md parity/PARITY_REPORT.md \
  --report-json parity/parity_report.json
```

### Run the Standalone Mock GCloud Internet

Test any Python `gcloud` or `gcloud-rs` command offline against our local TLS MITM GCP simulator:

```bash
./target/release/gcloud-mock-internet --bind 127.0.0.1:8443 --ca-out /tmp/mock-ca.pem

export CLOUDSDK_PROXY_TYPE=http
export CLOUDSDK_PROXY_ADDRESS=127.0.0.1
export CLOUDSDK_PROXY_PORT=8443
export CLOUDSDK_CORE_CUSTOM_CA_CERTS_FILE=/tmp/mock-ca.pem
```

### Re-compile from a New Upstream `google-cloud-sdk` Release

```bash
./target/release/gcloud-sdk-compiler compile \
  --sdk-root /path/to/google-cloud-sdk \
  --out registry/compiled/gcloud-registry.bin.zst \
  --summary registry/compiled/summary.json

# Diff two SDK releases to detect every added/removed/changed API or command:
./target/release/gcloud-sdk-compiler diff \
  --old old-registry.bin.zst \
  --new registry/compiled/gcloud-registry.bin.zst
```

---

## Documentation

- [METHODOLOGY.md](METHODOLOGY.md) — How 100% byte-for-byte parity with Python `gcloud` is guaranteed over time across weekly upstream SDK releases.
- [ARCHITECTURE.md](ARCHITECTURE.md) — Deep dive into the sharded binary registry, custom wire-exact HTTP/1.1 transport, and Mock GCloud Internet.
- [CONTRIBUTING.md](CONTRIBUTING.md) — How to add native commands, expand parity suites, and run benchmarks.
- [parity/PARITY_REPORT.md](parity/PARITY_REPORT.md) — Latest generated byte-for-byte parity & benchmark report.

## License

Apache License 2.0 — see [LICENSE](LICENSE).
