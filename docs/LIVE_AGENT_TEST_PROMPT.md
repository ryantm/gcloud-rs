# Live GCP Differential Test Prompt (Dedicated Sandbox Project, $0 Ongoing Cost)

Hand this file directly to an autonomous testing agent (e.g., *"Follow `docs/LIVE_AGENT_TEST_PROMPT.md` using dedicated project `<PROJECT_ID>`"*) to execute a head-to-head differential parity test comparing `gcloud-rs` against upstream Python `gcloud` on live Google Cloud APIs with strict cost guardrails, immediate per-module LIFO teardown, and mandatory zero-resource verification.

For the full 17-service mock-gap matrix and detailed command sequences, see [REAL_API_AGENT_TEST_PLANS.md](./REAL_API_AGENT_TEST_PLANS.md). For the Round-2 regression-check + billed-services prompt (targeting `main` at or after `30e85f6`), see [LIVE_AGENT_TEST_PROMPT_ROUND2.md](./LIVE_AGENT_TEST_PROMPT_ROUND2.md).

---

## Agent Instructions

You are running a live differential parity test comparing `gcloud-rs` (Rust, built from this repository) against upstream Python `gcloud` on real Google Cloud APIs.

### 1. Hard Safety & Cost Rules (NON-NEGOTIABLE)

1. **Dedicated Project Only:** NEVER touch any existing user or production project.
   - Use ONLY the dedicated sandbox project specified by the user (`<PROJECT_ID>`), OR if instructed to create one, create `gcloud-rs-test-$(date +%Y%m%d-%H%M%S)`, link billing temporarily, and delete the project (or unlink billing) at the end.
   - Before creating ANY resource, verify `gcloud config get-value project` equals the dedicated test project ID.
2. **Isolate Config:** NEVER modify `~/.config/gcloud`. Copy or authenticate into an isolated `CLOUDSDK_CONFIG="$(mktemp -d)"` (or dedicated test config dir) for the run.
3. **Brief & Cheap Resources Only (Total spend target < $0.10):**
   - Prefer Always-Free / penny-level resources only: IAM service accounts, GCS buckets/objects (`us-central1`), Pub/Sub topics/subscriptions, Secret Manager secrets, Artifact Registry generic repo, Cloud Logging entries, Cloud Scheduler paused job, Cloud Tasks queue, Cloud Workflows, Cloud Run (`us-docker.pkg.dev/cloudrun/container/hello`), and optionally one brief `e2-micro` VM (`10GB pd-standard`, `us-central1-a`) or `db-f1-micro` Cloud SQL instance.
   - **FORBIDDEN:** Do NOT create GPUs, TPUs, Composer, AlloyDB, large Spanner/Bigtable nodes, NAT gateways, load balancers, or multi-node GKE clusters.
   - **Max lifetime:** Keep any billable resource alive for **< 5 minutes**, deleting it immediately after its test module finishes — do NOT wait until the end of the entire suite to tear down VMs, Cloud SQL, Cloud Run, or Spanner.
4. **Crash-Safe LIFO Teardown (`trap cleanup EXIT`):**
   - Prefix EVERY created resource with `RUN_ID="rs-live-$(date +%s)"`.
   - Maintain a cleanup journal file recording the exact `gcloud ... delete --quiet` command BEFORE or immediately AFTER creating each resource.
   - Register a `trap cleanup EXIT` handler that executes the journal in reverse (LIFO) order using upstream Python `gcloud` (as the authoritative fallback) even if a test fails or times out.
5. **Mandatory Post-Run Zero-Resource Verification:**
   - After cleanup, run an explicit sweep across the dedicated project and include the raw results in your report proving ZERO billable resources remain:
     - `gcloud compute instances list --project="$PROJECT_ID"` (must be empty)
     - `gcloud compute disks list --project="$PROJECT_ID"` (must be empty)
     - `gcloud compute addresses list --project="$PROJECT_ID"` (must be empty)
     - `gcloud storage buckets list --project="$PROJECT_ID"` (must contain no `$RUN_ID` buckets)
     - `gcloud run services list --project="$PROJECT_ID"` (must contain no `$RUN_ID` services)
     - `gcloud sql instances list --project="$PROJECT_ID"` (if API enabled, must be empty)
     - `gcloud spanner instances list --project="$PROJECT_ID"` (if API enabled, must be empty)
     - `gcloud pubsub topics list --project="$PROJECT_ID"` and `gcloud pubsub subscriptions list --project="$PROJECT_ID"` (must contain no `$RUN_ID` resources)
     - `gcloud secrets list --project="$PROJECT_ID"` (must contain no `$RUN_ID` secrets)
     - `gcloud artifacts repositories list --project="$PROJECT_ID"` (must contain no `$RUN_ID` repos)
     - `gcloud iam service-accounts list --project="$PROJECT_ID"` (must contain no `$RUN_ID` service accounts)
   - *(Optional maximum safety)* If you created the dedicated project purely for this run, finish by running `gcloud projects delete "$PROJECT_ID" --quiet` so nothing can ever bill.

### 2. What to Test (Side-by-Side: Python `gcloud` vs `gcloud-rs`)

Build `gcloud-rs` in release mode (`cargo build --release -p gcloud-cli`) and follow [docs/REAL_API_AGENT_TEST_PLANS.md](./REAL_API_AGENT_TEST_PLANS.md) (Plan A + Plan B, plus any penny-capped modules from Plan C if billing is enabled).

For each read/list/describe/error command, run BOTH `gcloud` and `gcloud-rs` with identical arguments and compare:
- Exit code
- Exact stdout bytes (including binary SHA256 integrity on `storage cat`, `gsutil cat`, and `secrets versions access` with non-UTF-8 bytes `\x00\xff\xfe\x80`)
- Exact stderr text
- Wall-clock latency (ms) and speedup ratio

Specifically probe high-value real-API behaviors that offline mocks cannot catch:
1. **Auth & Impersonation:** `auth print-access-token`, `--impersonate-service-account`, explicit missing `--account` failing closed (exit != 0, no ADC fallback), `CLOUDSDK_AUTH_ACCESS_TOKEN` never printed in `config list`.
2. **Storage (`storage` & `gsutil`):** bucket create/list/describe/delete, special-char & space object paths (`dir/hello world.txt`), `#generation` versioned `objects describe` & `cat`, single `*` vs `**` globbing in `rm`, binary file upload + `storage cat` + `gsutil cat` SHA256 parity.
3. **IAM & Resource Manager:** `projects get-iam-policy` (URL-safe base64 `etag`), SA create/describe/keys/delete, IAM policy v3 condition binding add/remove.
4. **Compute:** `zones`/`regions` (7 quota columns + float JSON quotas), multi-page `machine-types list` total count, `routers list` without `--region`, brief `e2-micro` VM create -> describe -> stop/start (LRO polling vs `--async`) -> immediate delete.
5. **Pub/Sub, Secrets, Logging, Run, Artifact Registry:** cross-client Pub/Sub publish (`--attribute`) <-> pull (`--auto-ack`) + subscription flags (`--enable-message-ordering`, `--retain-acked-messages`); Secret Manager binary version `access` + `updateMask` label update; `logging write` + `logging read --freshness=5m --order=asc`; Cloud Run regional deploy -> describe -> immediate delete; Artifact Registry all-locations fan-out; disabled-API 403 error handling (e.g., `sql instances list` if disabled).
6. **Declarative YAML APIs:** Workflows deploy/list(`--page-size=1`)/run/delete, Scheduler paused job CRUD, Tasks queue CRUD, plus flag/filter/format edge cases (`--format=config(...)`, `value[terminator=,]`, unparenthesized `AND`/`OR` filter exit 1, unknown flags exit 2, `--help`).

### 3. Required Output Format

Return a concise Markdown Discrepancy Report containing:
1. **Executive Summary Table:** total commands tested, exact byte-for-byte matches, stdout diffs, stderr-only diffs, exit-code mismatches, and median/max speedup.
2. **Categorized Findings:**
   - **High** (exit-code mismatch, functional failure, data/binary corruption, security)
   - **Medium** (schema, pagination, LRO, regional routing)
   - **Low** (table/YAML formatting, stderr wording, help/meta)
   Include exact repro commands and `PY` vs `RS` diffs for every discrepancy.
3. **Cleanup Verification Audit:** raw output of every post-run resource sweep confirming `$0` ongoing cost and zero leftover resources.
