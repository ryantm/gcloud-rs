# Live Always-Free Tier GCP Testing (`gcloud-live-test`)

In addition to our offline deterministic **Mock GCloud Internet** (`gcloud-parity`), `gcloud-rs` ships **`gcloud-live-test`** to verify live end-to-end parity and real-world speedup against production Google Cloud APIs while staying **100% within Google Cloud's Always-Free Tier ($0.00)** and immediately cleaning up every provisioned resource.

## Safety & Zero-Cost Guardrails

1. **Hard Account Isolation**:
   - Uses a dedicated config directory (`~/.config/gcloud-rs-live-test`) completely isolated from your default `~/.config/gcloud` configuration so work accounts/projects are never touched.
   - Enforces `--account ryantmulligan@gmail.com` on every command and refuses to execute if that account is not authenticated in the isolated config.
2. **Never Auto-Enables Paid Services**:
   - Inspects `gcloud services list --enabled` and automatically sweeps **all enabled APIs** on the project with side-by-side Python `gcloud` vs Rust `gcloud-rs` read-only parity checks, cleanly skipping disabled APIs.
3. **Always-Free Tier CRUD Lifecycle Only**:
   - **IAM Service Account**: `$0.00` (created -> described side-by-side -> immediately deleted)
   - **Cloud Storage Bucket (`us-central1`)**: Always-Free 5 GB/mo in `us-central1` (created -> described side-by-side -> immediately deleted via `storage rm --recursive`)
   - **Pub/Sub Topic**: Always-Free 10 GB/mo (created -> described side-by-side -> 1 ping message published -> immediately deleted)
   - **Secret Manager Secret**: Always-Free 6 active secret versions/mo (created -> described side-by-side -> immediately deleted)
   - **BigQuery Dataset (`bq` native plugin)**: Always-Free 10 GB storage + 1 TB queries/mo (created -> `SELECT 1 AS answer` -> immediately deleted)
   - **Optional Compute `e2-micro` VM (`--include-vm`)**: Always-Free 1 `e2-micro` + 10 GB `pd-standard` in `us-central1-a` (created -> described side-by-side -> immediately deleted)
   - **Full Enabled API Sweep**: Automatically queries `services list --enabled` and runs side-by-side Python vs Rust read-only parity checks across **42 GCP API commands** (Storage, Cloud Run, Functions, Compute, Logging, Secret Manager, Pub/Sub, DNS, KMS, Cloud SQL, Artifact Registry, Cloud Build, GKE, Spanner, Bigtable, Firestore, Datastore, AlloyDB, Dataproc, Dataflow, Composer, Scheduler, Tasks, Monitoring, Cloud Deploy, Eventarc, Redis, Memcache, Filestore, Workflows, Vertex AI, Org Policies, Private CA, API Gateway, Endpoints) plus **4 live plugin checks** (`gke-gcloud-auth-plugin`, `docker-credential-gcloud`, `git-credential-gcloud`, `gcloud-crc32c`).
4. **Crash-Safe RAII Persistent Cleanup Journal**:
   - Before every resource creation call, the delete command is persisted to `~/.config/gcloud-rs-live-test/live-test-journals/journal-<run_id>.json`.
   - On completion, error, or panic, `LiveResourceGuard::drop` deletes all resources in strict reverse dependency order (LIFO) and verifies `0` leftover resources.
   - If the machine loses power or is `SIGKILL`ed mid-run, run `gcloud-live-test --cleanup-only` to finish deleting every journaled resource.

## Running Live Tests with `ryantmulligan@gmail.com`

### 1. Preview the complete plan (zero GCP calls)

```bash
./target/release/gcloud-live-test --dry-run
```

### 2. Authenticate `ryantmulligan@gmail.com` into the isolated config

```bash
CLOUDSDK_CONFIG=~/.config/gcloud-rs-live-test gcloud auth login ryantmulligan@gmail.com
```

### 3. Execute live Always-Free Tier parity & lifecycle suite

```bash
./target/release/gcloud-live-test --account ryantmulligan@gmail.com
# Or specify a specific project:
./target/release/gcloud-live-test --account ryantmulligan@gmail.com --project <YOUR_PROJECT_ID>
# Or include an Always-Free e2-micro VM lifecycle test:
./target/release/gcloud-live-test --account ryantmulligan@gmail.com --include-vm
```

### 4. Emergency / Interrupted-Run Cleanup Sweep

```bash
./target/release/gcloud-live-test --cleanup-only
```
