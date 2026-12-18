# Real-API Agent Test Plans & Mock Coverage Gap Matrix (`gcloud-rs` vs Upstream Python `gcloud`)

This document is designed so you can **hand any individual plan (Plans A, B, C, or D) directly to an autonomous testing agent** to execute head-to-head differential tests between upstream Python `gcloud` and `gcloud-rs` against live Google Cloud APIs or independent third-party GCP emulators. For a standalone ready-to-paste agent prompt enforcing a dedicated sandbox project, brief cheap resources, LIFO cleanup, and post-run zero-resource verification, see [LIVE_AGENT_TEST_PROMPT.md](./LIVE_AGENT_TEST_PROMPT.md).

Every plan specifies:
- **Exact cost tier & safety guardrails** (`$0.00` No-Billing, `$0.00` Always-Free Tier, or penny-capped Ephemeral Billed Sandbox)
- **What our local `gcloud-mock-internet` cannot verify** (why real-API testing matters for each service)
- **Self-contained differential harness (`diff_live`)** and exact command sequences
- **Mandatory LIFO cleanup commands** so zero lingering resources or charges remain
- **Standardized discrepancy report template** for filing fixes back into `gcloud-rs`

---

## Shared Harness Setup (Copy into Every Agent Prompt)

> **Safety Rule #1 (Config Isolation):** NEVER modify `~/.config/gcloud`. Always isolate test credentials in a dedicated `CLOUDSDK_CONFIG` directory (e.g., `~/.config/gcloud-rs-live-test`) or a temporary `mktemp -d`.
>
> **Safety Rule #2 (Strict Teardown):** Wrap every read-write plan in a `trap cleanup EXIT` that deletes every created resource in LIFO order, even if an assertion fails mid-run.

```bash
#!/usr/bin/env bash
set -uo pipefail

export CLOUDSDK_CONFIG="${CLOUDSDK_CONFIG:-$HOME/.config/gcloud-rs-live-test}"
export PROJECT_ID="${PROJECT_ID:?Set PROJECT_ID to your test GCP project}"
RS_BIN="${RS_BIN:-./target/release/gcloud-rs}"
PY_BIN="${PY_BIN:-gcloud}"

TMP_DIR="$(mktemp -d -t gcloud-diff.XXXXXX)"
PASS=0
FAIL=0

diff_live() {
  local label="$1"; shift
  local py_out="$TMP_DIR/py.out" py_err="$TMP_DIR/py.err"
  local rs_out="$TMP_DIR/rs.out" rs_err="$TMP_DIR/rs.err"
  local py_rc=0 rs_rc=0 t0 t1 py_ms rs_ms

  t0=$(date +%s%3N); "$PY_BIN" "$@" >"$py_out" 2>"$py_err" || py_rc=$?; t1=$(date +%s%3N); py_ms=$((t1 - t0))
  t0=$(date +%s%3N); "$RS_BIN" "$@" >"$rs_out" 2>"$rs_err" || rs_rc=$?; t1=$(date +%s%3N); rs_ms=$((t1 - t0))

  if [[ "$py_rc" == "$rs_rc" ]] && diff -u "$py_out" "$rs_out" >/dev/null && diff -u "$py_err" "$rs_err" >/dev/null; then
    PASS=$((PASS + 1))
    printf "[EXACT] %-55s py=%4dms rs=%3dms\n" "$label" "$py_ms" "$rs_ms"
  else
    FAIL=$((FAIL + 1))
    printf "[DIFF ] %-55s py_rc=%d rs_rc=%d py=%4dms rs=%3dms\n" "$label" "$py_rc" "$rs_rc" "$py_ms" "$rs_ms"
    diff -u "$py_out" "$rs_out" | head -n 40 | sed 's/^/  OUT: /' || true
    diff -u "$py_err" "$rs_err" | head -n 20 | sed 's/^/  ERR: /' || true
  fi
}
```

---

## Mock Coverage Gap Matrix (17 GCP Service Areas)

Local deterministic mocks (`gcloud-mock-internet`) validate wire serialization, CLI parsing, projections, filters, and offline regressions in milliseconds, **but cannot catch real Google backend quirks** such as:
- Multi-page `nextPageToken` + `aggregatedList` `warning: NO_RESULTS_ON_PAGE` scopes across 35+ regions / 100+ zones
- Long-Running Operation (LRO) polling loops vs `--async`
- Regional API host routing (`https://<region>-run.googleapis.com`, `https://<region>-aiplatform.googleapis.com`)
- Real Google RPC `error.details` (`ErrorInfo`, `PreconditionFailure`, `BadRequest`, `Help`) & `X-Goog-User-Project` quota headers
- Resumable / multipart uploads, binary byte integrity (non-UTF-8 payloads), CRC32C checksums, and IAM ETag 409 concurrency retries
- 170+ Declarative YAML APIs whose real backends enforce strict `updateMask`, typed int/bool JSON bodies, and field validation

| # | GCP Service Area | Key Mock Gaps vs Real GCP | Recommended Plan |
|---|---|---|---|
| 1 | **Compute Engine** | Multi-page `aggregatedList` (1,500+ machine types), `warning` scopes, LRO polling, `beta`/`alpha` paths, `memoryMb`->GB | Plan A (RO) + Plan B (`e2-micro` RW) |
| 2 | **Cloud Storage** | Resumable/multipart `cp`, binary SHA256 integrity, `delimiter` + `prefixes`, >1k object pagination, IAM/CORS/versioning | Plan D (`fake-gcs-server`) + Plan B (RW) |
| 3 | **IAM & Resource Manager** | `setIamPolicy` ETag 409 retry, IAM Conditions v3, SA keys CRUD, `--impersonate-service-account`, CRM v3, LRO on `projects create` | Plan A (RO) + Plan B (`$0.00` RW) |
| 4 | **Cloud Run** | Regional host `https://<region>-run.googleapis.com`, Knative v1 vs Run v2, revisions/traffic splits, `--allow-unauthenticated`, jobs execute | Plan A (RO) + Plan B (RW) |
| 5 | **GKE (`container`)** | Regional vs zonal endpoints, CA cert in `masterAuth`, non-destructive kubeconfig merge (`KUBECONFIG=a:b`), node-pools, cluster LROs | Plan A (RO) + Plan C (Billed Sandbox) |
| 6 | **Pub/Sub** | Subscription CRUD, `pull --auto-ack` + `:acknowledge`, attributes/ordering-key validation, `seek`, snapshots, pagination | Plan D (`pubsub-emulator`) + Plan B (RW) |
| 7 | **Secret Manager** | `versions add` (stdin/file/binary), `latest` alias + CRC32C verification, `updateMask`, `disable`/`enable`/`destroy`, regional secrets | Plan A (RO) + Plan B (RW) |
| 8 | **Cloud Logging** | `logging write`, `read` default 24h freshness filter + pagination, sinks CRUD (`uniqueWriterIdentity`), log-based metrics | Plan A (RO) + Plan B (RW) |
| 9 | **Cloud DNS** | Local transaction workflow (`record-sets transaction start/add/remove/execute`), `changes list/describe`, DNSSEC | Plan A (RO) + Plan C (Billed Sandbox) |
| 10 | **Cloud KMS** | Data-plane `encrypt`/`decrypt`/`asymmetric-sign`/`asymmetric-verify` (binary + AAD + CRC32C), key version destroy delay | Plan A (RO) + Plan C (Billed Sandbox) |
| 11 | **Cloud SQL** | `X-Goog-User-Project` header on user creds, `tiers`/`flags`, instance/DB/user CRUD + LRO polling, backups | Plan A (RO) + Plan C (Billed Sandbox) |
| 12 | **Artifact Registry** | 35+ location fan-out + partial errors, repo CRUD LRO, `packages`/`versions`/`tags`/`files`, `SIZE (MB)` formatting | Plan A (RO) + Plan B (RW) |
| 13 | **Cloud Build** | `builds submit` (tarball + GCS upload + LRO + log streaming), `builds log`, `triggers` CRUD, global vs regional paths | Plan A (RO) + Plan B (RW) |
| 14 | **Cloud Functions (Gen 1/2)** | Signed upload URL + LRO on `deploy`, `call`, `logs read`, Gen1 `v1/` vs Gen2 `v2/`, `regions`/`runtimes` list | Plan A (RO) + Plan B (RW) |
| 15 | **Data Services** (Firestore, Datastore, Spanner, Bigtable, AlloyDB, Dataproc, Dataflow, Composer, BigQuery) | Firestore `(default)` URL, Spanner `freeInstanceAvailability` & DDL, Dataflow `jobs:aggregated`, Composer/Bigtable multi-arg fan-out, BigQuery ZetaSQL | Plan D (`spanner-emulator`, `bigquery-emulator`) + Plan B (Firestore) + Plan C (Billed) |
| 16 | **Observability & Automation** (Monitoring, Scheduler, Tasks, Workflows, Eventarc, Asset, Org Policies) | Workflows deploy/run/executions, Scheduler/Tasks CRUD, Monitoring policies/channels CRUD, Asset pagination, `ai models list` stderr | Plan A (RO) + Plan B (RW) |
| 17 | **Declarative YAML Engine (210+ APIs)** | Real pagination (`--page-size=1`), typed int/bool JSON bodies, `updateMask` on PATCH, LRO polling vs `--async`, real error formatting | Plan B (RW via Workflows/Scheduler/Tasks/Monitoring) |

---

## Plan A: Zero-Cost Read-Only Live Parity Audit (`$0.00`, No Billing Account Required)

**Copy-paste prompt for an agent:**
> Run Plan A from `docs/REAL_API_AGENT_TEST_PLANS.md` against project `<PROJECT_ID>` using isolated `CLOUDSDK_CONFIG=~/.config/gcloud-rs-live-test`. Execute strictly read-only commands side-by-side with Python `gcloud` and `gcloud-rs`, record exact stdout/stderr/exit-code diffs and latency speedups, and return a markdown discrepancy report categorized by severity (High: exit-code/behavioral, Medium: schema/output, Low: formatting/stderr).

### Test Cases

1. **Core Meta, Config, Auth, Formatting & Error Paths (Local + Live)**
   - `diff_live "version" version`
   - `diff_live "config list" config list`
   - `diff_live "config list --all" config list --all`
   - `diff_live "config get-value core/nonexistent" config get-value core/nonexistent` (expect rc=1)
   - `diff_live "unknown flag rejection" projects list --limit=1 --not-a-real-flag` (expect rc=2)
   - `diff_live "unknown short flag" projects list -z` (expect rc=2)
   - `diff_live "bad verbosity" projects list --verbosity=bogus` (expect rc=2)
   - `diff_live "invalid filter" projects list --filter="name =="` (expect rc=1)
   - `diff_live "invalid format" projects list --format="bogusformat()"` (expect rc=1)
   - `diff_live "auth list json" auth list --format=json`
   - `diff_live "auth print-access-token" auth print-access-token`

2. **Resource Manager, IAM, Services, Billing (Free on any project)**
   - `diff_live "projects list table" projects list --limit=5`
   - `diff_live "projects list page-size=2" projects list --page-size=2 --limit=4 --format=json`
   - `diff_live "projects describe yaml" projects describe "$PROJECT_ID"`
   - `diff_live "projects get-iam-policy json" projects get-iam-policy "$PROJECT_ID" --format=json` (verify URL-safe base64 `etag`!)
   - `diff_live "projects get-iam-policy yaml" projects get-iam-policy "$PROJECT_ID"`
   - `diff_live "iam sa list" iam service-accounts list --project="$PROJECT_ID"`
   - `diff_live "iam roles list project" iam roles list --project="$PROJECT_ID" --format=json`
   - `diff_live "iam roles describe viewer" iam roles describe roles/viewer`
   - `diff_live "services list enabled" services list --enabled --project="$PROJECT_ID"`
   - `diff_live "services list available" services list --available --limit=5 --project="$PROJECT_ID" --format=json`
   - `diff_live "billing accounts list" billing accounts list`
   - `diff_live "billing projects describe" billing projects describe "$PROJECT_ID"`

3. **Multi-Page Pagination, Regional Routing & Disabled-API Error Parity**
   - `diff_live "compute zones list" compute zones list --project="$PROJECT_ID"`
   - `diff_live "compute regions list table" compute regions list --project="$PROJECT_ID" --limit=5` (7 quota columns!)
   - `diff_live "compute regions describe json" compute regions describe us-central1 --project="$PROJECT_ID" --format=json` (float quotas!)
   - `diff_live "compute machine-types all" compute machine-types list --project="$PROJECT_ID" --limit=10 --format=json` (multi-page `aggregatedList`)
   - `diff_live "compute routers list all" compute routers list --project="$PROJECT_ID" --format=json`
   - `diff_live "beta compute zones list" beta compute zones list --project="$PROJECT_ID" --limit=3 --format=json`
   - `diff_live "artifacts locations list" artifacts locations list --project="$PROJECT_ID" --format=json`
   - `diff_live "artifacts repos all-locs" artifacts repositories list --project="$PROJECT_ID" --format=json`
   - `diff_live "run services list all" run services list --project="$PROJECT_ID" --format=json`
   - `diff_live "run services list regional" run services list --region=us-central1 --project="$PROJECT_ID" --format=json`
   - `diff_live "logging logs list" logging logs list --project="$PROJECT_ID"`
   - `diff_live "logging read freshness" logging read --limit=3 --project="$PROJECT_ID" --format=json`
   - `diff_live "monitoring policies list" monitoring policies list --project="$PROJECT_ID"`
   - `diff_live "monitoring channels GA rejected" monitoring channels list --project="$PROJECT_ID"` (expect rc=2!)
   - `diff_live "beta monitoring channels list" beta monitoring channels list --project="$PROJECT_ID" --format=json`
   - `diff_live "spanner instance-configs list" spanner instance-configs list --project="$PROJECT_ID"`
   - `diff_live "sql instances list (check 403 if disabled)" sql instances list --project="$PROJECT_ID" --format=json`
   - `diff_live "storage ls (check empty rc=1)" storage ls --project="$PROJECT_ID"`
   - `diff_live "storage buckets list" storage buckets list --project="$PROJECT_ID"`
   - `diff_live "dataflow jobs list aggregated" dataflow jobs list --project="$PROJECT_ID" --format=json`
   - `diff_live "ai models list regional" ai models list --region=us-central1 --project="$PROJECT_ID"`
   - `diff_live "404 missing project" projects describe nonexistent-proj-0000000000` (expect rc=1)
   - `diff_live "404 missing zone" compute zones describe bogus-zone-99 --project="$PROJECT_ID"` (expect rc=1)

---

## Plan B: Always-Free Tier Lifecycle & Mutation Parity Plan (`$0.00`, Billing Enabled + Strict LIFO Cleanup)

> **Prerequisites:** A dedicated sandbox GCP project with billing attached (required by GCP to enable Compute/Storage/Run/PubSub/Secrets/Artifact Registry/Workflows), **no production workloads**, and a `$1.00` billing budget alert. Every resource below falls squarely inside Google Cloud's **Always-Free Tier** and is deleted immediately on exit (`RUN_ID="rs-test-$(date +%s)"`).

**Copy-paste prompt for an agent:**
> Execute Plan B from `docs/REAL_API_AGENT_TEST_PLANS.md` on sandbox project `<SANDBOX_PROJECT>` using isolated `CLOUDSDK_CONFIG`. Use a unique `RUN_ID` prefix for every created resource, wrap execution in an `EXIT` cleanup trap that deletes all resources in LIFO order, verify `gcloud` vs `gcloud-rs` parity on every CRUD + LRO + binary + pagination step, and confirm zero leftover resources after cleanup.

### Module B1 — IAM, Service Accounts, Keys, Conditions & Impersonation (`$0.00`)
1. Create SA `sa-$RUN_ID` via `gcloud-rs iam service-accounts create`, describe with both `gcloud` and `gcloud-rs` (check `disabled: false` proto3 parity).
2. Create a user-managed key (`iam service-accounts keys create`), diff `keys list --iam-account=... --managed-by=user`, delete the key.
3. Add & remove an IAM binding with a `--condition` (`projects add-iam-policy-binding` / `remove-iam-policy-binding`), diff `projects get-iam-policy` (verify ETag URL-safe base64 & policy version 3).
4. Grant `roles/iam.serviceAccountTokenCreator` to your test user on `sa-$RUN_ID`, wait ~15s for IAM propagation, and diff:
   - `gcloud projects describe "$PROJECT_ID" --impersonate-service-account="sa-$RUN_ID@$PROJECT_ID.iam.gserviceaccount.com" --format=json`
   - `gcloud-rs projects describe "$PROJECT_ID" --impersonate-service-account="sa-$RUN_ID@$PROJECT_ID.iam.gserviceaccount.com" --format=json`
5. Cleanup: revoke binding, delete `sa-$RUN_ID`.

### Module B2 — Cloud Storage Full Lifecycle, Binary Integrity & Wildcards (`$0.00`, US Always-Free 5 GB)
1. Create bucket `gs://bkt-$RUN_ID` (`--location=us-central1 --uniform-bucket-level-access`).
2. Diff `storage buckets list --format=json`, `storage buckets list` (YAML), `storage buckets describe gs://bkt-$RUN_ID --format=json`.
3. Upload:
   - Small text file (`dir/hello world.txt` — tests space & slash RFC 3986 encoding)
   - Special-char name (`a.b-c_d~e.txt` — tests unreserved character encoding)
   - Random 12 MiB binary file (`dd if=/dev/urandom bs=1M count=12` — tests resumable upload + non-UTF-8 byte integrity!)
4. Diff:
   - `storage ls gs://bkt-$RUN_ID`
   - `storage ls gs://bkt-$RUN_ID/dir/`
   - `storage objects list "gs://bkt-$RUN_ID/**" --format=json`
   - `storage objects describe "gs://bkt-$RUN_ID/a.b-c_d~e.txt" --format=json`
   - `storage cat "gs://bkt-$RUN_ID/dir/hello world.txt"`
   - Download binary via both clients and compare `sha256sum`!
5. Cleanup: `storage rm -r gs://bkt-$RUN_ID/**` then `storage buckets delete gs://bkt-$RUN_ID`.

### Module B3 — Pub/Sub Publish, Attributes, Ordering Keys & Pull Auto-Ack (`$0.00`, 10 GB/mo)
1. Create topic `t-$RUN_ID` with `gcloud-rs` and subscription `s-$RUN_ID` with `gcloud` (cross-client creation!).
2. Diff `pubsub topics list/describe` and `pubsub subscriptions list/describe`.
3. Publish with `--message="hello" --attribute=k1=v1,k2=v2` via `gcloud-rs`, pull with `--auto-ack --format=json` via `gcloud` (verify `attributes` and `data` match!).
4. Publish via `gcloud`, pull with `--auto-ack --format=json` via `gcloud-rs` (verify `ackStatus: "SUCCESS"` and message is actually acknowledged on a second pull!).
5. Cleanup: `pubsub subscriptions delete s-$RUN_ID` then `pubsub topics delete t-$RUN_ID`.

### Module B4 — Secret Manager Binary Payloads, CRC32C & `updateMask` (`$0.00`, 6 active versions)
1. Create secret `sec-$RUN_ID` (`--replication-policy=automatic`).
2. Diff `secrets list` (verify `REPLICATION_POLICY` shows `automatic`!).
3. Add version 1 (UTF-8 text) and version 2 (raw binary bytes `\x00\xff\xfe\x80`).
4. Diff `secrets versions list sec-$RUN_ID --page-size=1`, `secrets versions access latest --secret=sec-$RUN_ID` (compare raw bytes via `xxd`/`sha256sum`!).
5. Update labels (`secrets update sec-$RUN_ID --update-labels=env=parity`) — verifies real `updateMask` handling!
6. Cleanup: `secrets delete sec-$RUN_ID --quiet`.

### Module B5 — Compute Engine `e2-micro` Lifecycle & LRO Polling (`$0.00`, Always-Free US `e2-micro` + 10 GB pd-standard)
1. Create `vm-$RUN_ID` (`--zone=us-central1-a --machine-type=e2-micro --boot-disk-size=10GB --boot-disk-type=pd-standard`).
2. Diff `compute instances list` (table + JSON), `compute instances describe vm-$RUN_ID --zone=us-central1-a` (YAML + JSON), `compute disks list`.
3. Test `compute instances stop vm-$RUN_ID --zone=us-central1-a` (observe LRO polling vs `--async`) -> `start` -> `reset`.
4. Test multi-page `compute machine-types list --project="$PROJECT_ID"` (compare total row count between Python and Rust!).
5. Cleanup: `compute instances delete vm-$RUN_ID --zone=us-central1-a --quiet`.

### Module B6 — Cloud Run, Artifact Registry, Logging, Workflows, Scheduler & Tasks (`$0.00` Always-Free)
1. **Cloud Run**: Deploy `hello-$RUN_ID` (`--image=us-docker.pkg.dev/cloudrun/container/hello --region=us-central1 --allow-unauthenticated`). Diff `run services list`, `run services list --region=us-central1`, `run services describe hello-$RUN_ID --region=us-central1` (verifies regional host `https://us-central1-run.googleapis.com`!). Cleanup: `run services delete hello-$RUN_ID --region=us-central1 --quiet`.
2. **Artifact Registry**: Create generic repo `repo-$RUN_ID` (`--repository-format=generic --location=us-central1`). Diff `artifacts repositories list` (all-locations fan-out!) and `artifacts repositories describe repo-$RUN_ID --location=us-central1`. Cleanup: `artifacts repositories delete repo-$RUN_ID --location=us-central1 --quiet`.
3. **Cloud Logging**: `logging write log-$RUN_ID "parity-msg-$RUN_ID" --severity=NOTICE`, wait 5s, diff `logging read "logName:\"log-$RUN_ID\"" --freshness=5m --limit=5 --format=json` and `logging logs list`.
4. **Declarative YAML Stress Test (Workflows + Scheduler + Tasks + Monitoring)**:
   - Deploy minimal 3-line YAML workflow `wf-$RUN_ID` -> `workflows list --page-size=1` -> `workflows run wf-$RUN_ID` -> `workflows executions list` -> `workflows delete wf-$RUN_ID --quiet`.
   - Create paused Cloud Scheduler HTTP job `job-$RUN_ID` -> `scheduler jobs list/describe/resume/pause` -> `scheduler jobs delete job-$RUN_ID --quiet`.
   - Create Cloud Tasks queue `q-$RUN_ID` -> `tasks queues list/describe` -> `tasks queues delete q-$RUN_ID --quiet`.
   - **What this specifically validates**: Declarative `nextPageToken` pagination, typed int/bool JSON body fields, PATCH `updateMask`, and LRO behavior on real Google APIs!

---

## Plan C: Ephemeral Billed-Sandbox Parity Plan (Penny-Capped, Immediate Teardown)

> **Estimated cost if torn down within 10 minutes:** `< $0.15` total. Run **only** on a dedicated disposable sandbox project with a `$5` budget cap and `trap cleanup EXIT`.

| Module | Service | Exact Test Flow | Immediate Cleanup | Est. Cost |
|---|---|---|---|---|
| **C1** | **GKE (`container`)** | `clusters create-auto gke-$RUN_ID --region=us-central1` -> `clusters list/describe` -> test `get-credentials` **twice** onto a pre-populated `KUBECONFIG=fileA:fileB` (verify existing clusters in `fileA` are preserved & `fileB` untouched!) -> run `gke-gcloud-auth-plugin` -> `kubectl get ns` | `clusters delete gke-$RUN_ID --region=us-central1 --quiet` | ~$0.05 |
| **C2** | **Cloud SQL** | `sql instances create sql-$RUN_ID --tier=db-f1-micro --region=us-central1` -> diff `sql instances list/describe` (verifies `X-Goog-User-Project`!) -> `sql databases create/list/delete` -> `sql tiers list` / `sql flags list` | `sql instances delete sql-$RUN_ID --quiet` | ~$0.01 |
| **C3** | **Cloud DNS** | `dns managed-zones create z-$RUN_ID --dns-name=parity.example.com. --description=test` -> diff `managed-zones list/describe` -> `record-sets transaction start/add/describe/execute` -> diff `record-sets list` -> remove record | `dns managed-zones delete z-$RUN_ID --quiet` | < $0.01 |
| **C4** | **Cloud KMS** | `kms keyrings create kr-$RUN_ID --location=global` -> `kms keys create k1 --keyring=kr-$RUN_ID --location=global --purpose=encryption` -> binary `kms encrypt` (Python) -> `kms decrypt` (Rust) & vice-versa -> compare SHA256 | `kms keys versions destroy 1 --key=k1 --keyring=kr-$RUN_ID --location=global` (note: KMS keyrings are permanent & free once versions are destroyed) | < $0.01 |
| **C5** | **Data Services** | Ephemeral Spanner 100-PU instance (`spanner instances create/list/describe/delete` + DB DDL), Bigtable dev cluster (`bigtable clusters list --instances=a,b`), Dataproc single-node cluster (`dataproc clusters list` without `--region` error check) | Delete all created instances/clusters immediately | ~$0.05 |

---

## Plan D: Offline Industry-Emulator Parity Plan (`$0.00`, Zero Credentials, CI-Ready)

We maintain an automated script, [scripts/test-industry-emulators.sh](../scripts/test-industry-emulators.sh), that launches **4 independent third-party / official GCP mock servers** locally and diffs upstream Python `gcloud` vs `gcloud-rs` byte-for-byte with wall-clock timing:

1. **`fsouza/fake-gcs-server`** (Go independent GCS server) — tests `storage ls`, `buckets create/list/describe/delete`, `objects list/describe` (snake_case display schema, local timezone timestamps, wildcard matching), `storage cat`, `storage rm`, and `gsutil` multicall via `STORAGE_EMULATOR_HOST`.
2. **Official Google Cloud `pubsub-emulator`** — tests `pubsub topics create/list/describe/delete`, `subscriptions create/list/describe/delete`, and bi-directional cross-client `topics publish --attribute` <-> `subscriptions pull --auto-ack`.
3. **Official Google Cloud `cloud-spanner-emulator`** — tests `spanner instance-configs list`, `instances create/list/describe/delete`, and `databases create/list/describe/delete` (JSON + default table parity).
4. **`goccy/bigquery-emulator`** (Go + ZetaSQL) — tests `bq mk`, `bq ls`, `bq query --use_legacy_sql=false`, and `bq rm` via `BIGQUERY_EMULATOR_HOST`.

### Run Locally (NixOS / Nix Flakes)

```bash
nix shell --impure --expr '
  let pkgs = import <nixpkgs> {}; in [
    (pkgs.google-cloud-sdk.withExtraComponents [
      pkgs.google-cloud-sdk.components.pubsub-emulator
      pkgs.google-cloud-sdk.components.cloud-spanner-emulator
    ])
    pkgs.fake-gcs-server
    pkgs.bigquery-emulator
    pkgs.jdk21_headless
    pkgs.curl
  ]
' -c ./scripts/test-industry-emulators.sh ./target/release/gcloud-rs
```

---

## Discrepancy Report Format (For Agents Reporting Back)

When an agent completes Plan A, B, or C, have it return a report using this schema so findings can be turned directly into `parity/suites/` regression cases:

```markdown
### [Severity: High|Medium|Low] <Short Title>
- **Plan / Module:** e.g. Plan B / Module B2
- **Exact Command:** `gcloud ...`
- **Exit Code:** Python=`<rc>` vs Rust=`<rc>`
- **Stdout Diff:** (unified diff)
- **Stderr Diff:** (unified diff)
- **Wire Trace (if applicable):** Re-run with `--log-http` on both clients and paste differing URL/method/headers/body.
- **Suggested Mock Fixture:** How `gcloud-mock-internet` should be updated to catch this offline forever.
```
