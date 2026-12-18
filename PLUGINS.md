# gcloud-rs Plugins & Companion Binaries

`gcloud-rs` catalogs and supports **all 38 official Google Cloud SDK components and plugins** (synchronized with `dl.google.com/dl/cloudsdk/channels/rapid/components-2.json`), compiled into a **single BusyBox-style multicall binary (`gcloud`, ~9.5 MB)** that dispatches all **10 companion plugin applets** in O(1) via `argv[0]` symlinks (shrinking total distribution size ~5x from ~48 MB to ~9.5 MB), plus **5 native Rust local emulators**, built-in `alpha`/`beta`/`preview` tracks, and the `gcloud components` manager.

## Single Multicall Binary Usage

```bash
# List all compiled-in plugin applets:
gcloud --list-applets

# Install symlinks for Docker, Git, kubectl, bq, gsutil, cbt, crc32c, cloud-run-proxy:
gcloud components install-links --dir ~/.local/bin

# Or invoke any plugin directly without symlinks:
gcloud --multicall gke-gcloud-auth-plugin
gcloud --multicall gcloud-crc32c -d 123456789
```

## Native Rust Companion Binaries (`crates/gcloud-plugins`)

| Binary | Replaces | Protocol / API | Status |
|---|---|---|---|
| `docker-credential-gcloud` | Python `docker-credential-gcloud` | Docker credential helper JSON (`get`, `list`, `store`, `erase`, `version`) | Native Rust (exact byte parity) |
| `docker-credential-gcr` | `docker-credential-gcr` | GCR / Artifact Registry Docker helper (`get`, `list`, `configure-docker`) | Native Rust |
| `git-credential-gcloud` | `git-credential-gcloud.sh` | Git credential helper wire protocol (`get`, `store`, `erase`) | Native Rust (exact byte parity) |
| `gke-gcloud-auth-plugin` | `gke-gcloud-auth-plugin` | Kubernetes `client.authentication.k8s.io/v1beta1` `ExecCredential` JSON | Native Rust (exact schema parity) |
| `gcloud-crc32c` | Go `gcloud-crc32c` | Castagnoli CRC32C (`-d`, `-e`, `-l`, `-o`, `FILE_PATH`) | Native Rust (exact hash parity) |
| `bq` | Python `bq` CLI | BigQuery REST API v2 (`ls`, `show`, `mk`, `rm`, `query`, `version`) | Native Rust |
| `gsutil` | Python `gsutil` CLI | Cloud Storage JSON API v1 (`ls`, `cat`, `mb`, `rb`, `rm`, `stat`, `hash`, `version`) | Native Rust |
| `cbt` | Go `cbt` CLI | Bigtable Admin API v2 (`listinstances`, `ls`, `createtable`, `deletetable`, `version`) | Native Rust |
| `cloud-run-proxy` | Go `cloud-run-proxy` | Local authenticating HTTP reverse proxy (`-host`, `-bind`, `-port`, `-token`) | Native Rust |

## Native Local Emulators (`gcloud emulators`)

Zero-JVM, sub-millisecond startup local HTTP/REST emulators and `env-init` generators:
- `gcloud emulators pubsub start|env-init` (`PUBSUB_EMULATOR_HOST`, default `:8085`)
- `gcloud emulators firestore start|env-init` (`FIRESTORE_EMULATOR_HOST`, default `:8080`)
- `gcloud emulators datastore start|env-init` (`DATASTORE_EMULATOR_HOST`, default `:8081`)
- `gcloud emulators bigtable start|env-init` (`BIGTABLE_EMULATOR_HOST`, default `:8086`)
- `gcloud emulators spanner start|env-init` (`SPANNER_EMULATOR_HOST`, default `:9020`)

## Complete 38-Component Official Catalog (`gcloud components`)

Run `gcloud-rs components list` to view all 38 official Google Cloud SDK components (`alpha`, `anthos-auth`, `app-engine-go`, `app-engine-java`, `app-engine-python`, `app-engine-python-extras`, `beta`, `bigtable`, `bq`, `bqms`, `bundled-python3-unix`, `cbt`, `cloud-datastore-emulator`, `cloud-firestore-emulator`, `cloud-run-proxy`, `cloud-spanner-emulator`, `cloud-sql-proxy`, `config-connector`, `core`, `docker-credential-gcr`, `enterprise-certificate-proxy`, `gcloud-crc32c`, `gke-gcloud-auth-plugin`, `gsutil`, `istioctl`, `kubectl`, `kubectl-oidc`, `local-extract`, `log-streaming`, `nomos`, `package-go-module`, `pkg`, `preview`, `pubsub-emulator`, `sbom-extractor`, `spanner-cli`, `spanner-migration-tool`, `universal-maker`), install/register external components (`gcloud-rs components install <id>`), remove (`gcloud-rs components remove <id>`), and update (`gcloud-rs components update`).
