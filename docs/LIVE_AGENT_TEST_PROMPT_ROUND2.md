# Live GCP Differential Test Prompt — Round 2 (Regression Check + Billed Services)

Hand this file directly to an autonomous testing agent (e.g., *"Follow `docs/LIVE_AGENT_TEST_PROMPT_ROUND2.md` in `https://github.com/ryantm/gcloud-rs` using dedicated project `ryan-test-project-gcloud-rs`"*).

This Round-2 plan builds on the Round-1 live report (which found 7 discrepancies on `ryan-test-project-gcloud-rs` with billing disabled, all fixed in `30e85f6`):
- **Part 1 (`$0.00`, No Billing Needed):** Verifies all 7 Round-1 fixes live, plus tests real end-to-end **Service Account Impersonation** (now enabled by newly ported `iam service-accounts add-iam-policy-binding`) and `projects set-iam-policy` / `iam service-accounts keys create` (`0600` perms).
- **Part 2 (`< $0.10` total, `$0.00` ongoing — Runs automatically if billing is enabled on the sandbox project):** Exercises the 6 live service areas skipped in Round 1 due to disabled billing — **Cloud Storage + `gsutil` binary integrity**, **Secret Manager binary payloads + `updateMask`**, **Compute Engine (`e2-micro` lifecycle + 7-column quotas + multi-page `machine-types`)**, **Cloud Run regional**, **Artifact Registry 35+ location fan-out**, and **Declarative YAML APIs (Workflows, Scheduler, Tasks)**.

---

## Agent Instructions

You are running Round 2 of live differential parity testing comparing `gcloud-rs` (built from `main` at or after commit `30e85f6`) against upstream Python `gcloud` on real Google Cloud APIs.

### 0. Setup & Hard Safety / Cost Rules (NON-NEGOTIABLE)

1. **Pull Latest `main` & Build Release Binary:**
   ```bash
   git pull --ff-only origin main
   cargo build --release -p gcloud-cli
   ```
   Verify `git rev-parse --short HEAD` is at or after `30e85f6`.
2. **Dedicated Sandbox Project Only:** Use ONLY `ryan-test-project-gcloud-rs` (or the dedicated project specified by the user). NEVER touch any other project.
3. **Config Isolation:** NEVER modify `~/.config/gcloud`. Use an isolated `CLOUDSDK_CONFIG="$(mktemp -d)"` (or dedicated test config dir).
4. **Brief & Cheap Resources Only (Total spend target `< $0.10`, `$0.00` ongoing):**
   - Check `gcloud billing projects describe "$PROJECT_ID" --format='value(billingEnabled)'`.
   - Always run **Part 1** (`$0.00`).
   - Run **Part 2** ONLY if `billingEnabled` is `True`. (If `False`, note which APIs were skipped and proceed straight to Part 3 cleanup verification.)
   - **FORBIDDEN:** Do NOT create GPUs, TPUs, Composer, AlloyDB, Spanner, Bigtable, NAT gateways, load balancers, or GKE clusters.
   - **Immediate Per-Module Teardown:** Delete every created VM, Cloud Run service, bucket, secret, repo, workflow, job, and queue **immediately at the end of its module** (max lifetime `< 5 minutes`) — never wait until the end of the script.
5. **Crash-Safe LIFO Teardown (`trap cleanup EXIT`):**
   - Prefix EVERY created resource with `RUN_ID="rs-live2-$(date +%s)"`.
   - Append each resource's authoritative `gcloud ... delete --quiet` command to a cleanup journal BEFORE/IMMEDIATELY AFTER creation, and execute the journal in reverse (LIFO) order inside `trap cleanup EXIT`.

---

## Part 1: Verify All 7 Round-1 Fixes + Full IAM Impersonation (`$0.00`, No Billing Needed)

Run side-by-side (`gcloud` vs `gcloud-rs`) and confirm EVERY ONE of the Round-1 regressions is now resolved:

### 1A. SDK Root, Installation Properties, Version & Format Fixes
1. `diff_live "version (all installed SDK components)" version`
2. `diff_live "config list (with installation properties)" config list`
3. `diff_live "config list --all (with installation properties)" config list --all`
4. `diff_live "unquoted value[terminator=,] exit 1" config list --format='value[terminator=,](core.project)'` (both exit `1`)
5. `diff_live "quoted value[terminator=','] exact" projects describe "$PROJECT_ID" --format="value[terminator=','](projectId,lifecycleState)"` (both exit `0`, byte-exact)
6. `diff_live "empty logging read yaml (no Listed 0 items)" logging read 'logName:"nonexistent-rs-live2"' --freshness=5m --limit=5 --project="$PROJECT_ID"` (stderr must be empty on both!)
7. `diff_live "dataflow jobs list no-region warning" dataflow jobs list --project="$PROJECT_ID" --format=json` (verify exact `--region` warning on stderr + `[]` stdout!)

### 1B. Disabled-API 403 `--format=json` Consistency (Skip any API already enabled)
For any of these APIs that are still disabled on `$PROJECT_ID`, verify stdout (`[]` vs empty) matches Python byte-for-byte:
- `diff_live "403 json artifacts locations" artifacts locations list --project="$PROJECT_ID" --format=json` (expect empty stdout on both)
- `diff_live "403 json artifacts repos" artifacts repositories list --project="$PROJECT_ID" --format=json` (expect empty stdout on both)
- `diff_live "403 json run services" run services list --project="$PROJECT_ID" --format=json` (expect empty stdout on both)
- `diff_live "403 json run services regional" run services list --region=us-central1 --project="$PROJECT_ID" --format=json` (expect empty stdout on both)
- `diff_live "403 json compute machine-types" compute machine-types list --project="$PROJECT_ID" --limit=10 --format=json` (expect `[]` on both)
- `diff_live "403 json compute routers" compute routers list --project="$PROJECT_ID" --format=json` (expect `[]` on both)

### 1C. Newly Ported IAM CRUD, Conditions, Keys & Live Impersonation
1. Create test SA `sa-$RUN_ID` via **`gcloud-rs`** (`iam service-accounts create`), verify `iam service-accounts describe` matches Python (YAML + JSON).
2. **SA Keys CRUD (`gcloud-rs` native):**
   - Create key via **`gcloud-rs`**: `gcloud-rs iam service-accounts keys create "$TMP_DIR/key.json" --iam-account="$SA" --project="$PROJECT_ID"`.
   - Verify file mode is `0600` (`stat -c '%a'`), valid JSON with `"type": "service_account"`, and stderr matches `created key [...] of type [json] as [...] for [...]`.
   - Diff `iam service-accounts keys list --iam-account="$SA" --managed-by=user` (table & JSON — must exclude `SYSTEM_MANAGED` keys!).
   - Diff `iam service-accounts keys list --iam-account="$SA" --managed-by=system --format=json`.
   - Delete key via **`gcloud-rs`**: `gcloud-rs iam service-accounts keys delete "$KEY_ID" --iam-account="$SA" --project="$PROJECT_ID" --quiet` (verify exact stderr!).
3. **Project IAM Policy Bindings with Conditions (`gcloud-rs` native):**
   - Diff rejection of conditional binding on basic role `roles/viewer` (both must exit `1` with exact error message before hitting API!).
   - Add conditional binding on a non-basic role (`roles/logging.viewer`) via **`gcloud-rs`**:
     ```bash
     gcloud-rs projects add-iam-policy-binding "$PROJECT_ID" \
       --member="serviceAccount:$SA" \
       --role="roles/logging.viewer" \
       --condition='expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond'
     ```
   - Diff `projects get-iam-policy "$PROJECT_ID"` (YAML + JSON — verify version 3, condition, URL-safe base64 `etag`).
   - Remove the conditional binding via **`gcloud-rs`** (`projects remove-iam-policy-binding` with same `--condition`).
4. **Live Service Account Impersonation (End-to-End):**
   - Grant active test user `roles/iam.serviceAccountTokenCreator` on `$SA` via **`gcloud-rs iam service-accounts add-iam-policy-binding "$SA" --member="user:$ACTIVE_USER" --role="roles/iam.serviceAccountTokenCreator"`** (also grant `$SA` `roles/browser` on `$PROJECT_ID` briefly).
   - Wait 15–30s for IAM propagation (retry up to 3x if 403).
   - Diff:
     - `diff_live "impersonated projects describe" projects describe "$PROJECT_ID" --impersonate-service-account="$SA" --format=json`
     - Verify `gcloud-rs auth print-access-token --impersonate-service-account="$SA"` prints a valid `ya29.` token!
   - **Immediate Cleanup:** Remove `roles/browser` binding from `$PROJECT_ID`, remove `serviceAccountTokenCreator` binding, delete `sa-$RUN_ID`, and `rm -f "$TMP_DIR/key.json"`.

---

## Part 2: Billed-Services Live Parity (Run ONLY if `billingEnabled == True`, `< $0.10` total)

Enable only the required APIs per module and **tear down each module's resources immediately** before starting the next module:

### 2A. Cloud Storage & `gsutil` Binary Integrity (`$0.00` Always-Free)
1. Create bucket `gs://bkt-$RUN_ID` (`--location=us-central1 --uniform-bucket-level-access`) with `gcloud-rs`.
2. Diff `storage buckets list` (YAML & JSON), `storage buckets describe gs://bkt-$RUN_ID` (YAML & JSON), `storage ls --project="$PROJECT_ID"`.
3. Upload:
   - Text file with spaces: `dir/hello world.txt`
   - Unreserved chars file: `a.b-c_d~e.txt`
   - Random 4 MiB binary file (`dd if=/dev/urandom bs=1M count=4`) containing arbitrary non-UTF-8 bytes (`bin/random.bin`).
4. Diff:
   - `storage ls gs://bkt-$RUN_ID` and `storage ls gs://bkt-$RUN_ID/dir/`
   - `storage objects list "gs://bkt-$RUN_ID/**" --format=json`
   - `storage objects describe "gs://bkt-$RUN_ID/dir/hello world.txt" --format=json`
   - Versioned `#generation` describe & `cat`: extract `generation` from `objects describe`, diff `storage objects describe "gs://bkt-$RUN_ID/a.b-c_d~e.txt#$GEN" --format=json` and `storage cat "gs://bkt-$RUN_ID/a.b-c_d~e.txt#$GEN"`.
   - **Binary byte integrity:** Run `storage cat gs://bkt-$RUN_ID/bin/random.bin` and `gsutil cat gs://bkt-$RUN_ID/bin/random.bin` (via `gcloud-rs` symlinked as `gsutil`) and assert `sha256sum` matches the uploaded file **byte-for-byte**!
   - **Single `*` vs `**` globbing:** Run `gcloud-rs storage rm "gs://bkt-$RUN_ID/*"` and verify nested `dir/hello world.txt` and `bin/random.bin` were **NOT** deleted!
5. **Immediate Cleanup:** `gcloud-rs storage rm -r "gs://bkt-$RUN_ID/**"` then `gcloud-rs storage buckets delete "gs://bkt-$RUN_ID"`.

### 2B. Secret Manager Binary Payloads & `updateMask` (`$0.00` Always-Free)
1. Create secret `sec-$RUN_ID` (`--replication-policy=automatic`).
2. Add version 1 (UTF-8 text) and version 2 (raw binary bytes: `printf '\x00\x01\xff\xfe\x80\x7f\x89PNG\r\n\x1a\n'`).
3. Diff `secrets list`, `secrets describe sec-$RUN_ID`, `secrets versions list sec-$RUN_ID --page-size=1`.
4. **Binary byte integrity:** Compare `sha256sum` of `gcloud secrets versions access latest --secret=sec-$RUN_ID` vs `gcloud-rs secrets versions access latest --secret=sec-$RUN_ID` (must match exact raw bytes!).
5. Update labels (`secrets update sec-$RUN_ID --update-labels=env=parity`) via `gcloud-rs` and verify label persisted via `gcloud secrets describe`.
6. **Immediate Cleanup:** `gcloud secrets delete sec-$RUN_ID --quiet`.

### 2C. Compute Engine (`e2-micro` Always-Free, `< 3 min` lifetime)
1. Diff read-only Compute endpoints now that `compute.googleapis.com` is enabled:
   - `compute zones list` (table & JSON), `compute zones describe us-central1-a` (YAML & JSON)
   - `compute regions list --limit=5` (verify all 7 quota columns!) & `compute regions describe us-central1 --format=json` (verify float quotas!)
   - `compute machine-types list --project="$PROJECT_ID" --format='value(name)' | wc -l` (verify multi-page `aggregatedList` total count matches Python!)
   - `compute routers list --project="$PROJECT_ID" --format=json` (no `--region`!)
   - `beta compute zones list --limit=3 --format=json`
2. Create one `e2-micro` VM (`vm-$RUN_ID`, `--zone=us-central1-a --machine-type=e2-micro --boot-disk-size=10GB --boot-disk-type=pd-standard`).
3. Diff `compute instances list` (table & JSON), `compute instances describe vm-$RUN_ID --zone=us-central1-a` (YAML & JSON), `compute disks list`.
4. Test `gcloud-rs compute instances stop vm-$RUN_ID --zone=us-central1-a` -> `start` -> **Immediate Cleanup:** `gcloud compute instances delete vm-$RUN_ID --zone=us-central1-a --quiet`.

### 2D. Cloud Run Regional & Artifact Registry Fan-Out (`$0.00` Always-Free)
1. **Cloud Run:** Deploy `hello-$RUN_ID` (`--image=us-docker.pkg.dev/cloudrun/container/hello --region=us-central1 --allow-unauthenticated`). Diff `run services list`, `run services list --region=us-central1`, `run services describe hello-$RUN_ID --region=us-central1` (YAML & JSON). **Immediate Cleanup:** `gcloud run services delete hello-$RUN_ID --region=us-central1 --quiet`.
2. **Artifact Registry:** Create generic repo `repo-$RUN_ID` (`--repository-format=generic --location=us-central1`). Diff `artifacts locations list --format=json`, `artifacts repositories list` (all-locations 35+ region fan-out!), and `artifacts repositories describe repo-$RUN_ID --location=us-central1`. **Immediate Cleanup:** `gcloud artifacts repositories delete repo-$RUN_ID --location=us-central1 --quiet`.

### 2E. Declarative YAML Engine Live Stress Test (Workflows, Scheduler, Tasks — `$0.00` Always-Free)
1. **Workflows:** Deploy a 3-line YAML workflow `wf-$RUN_ID` (`main: { steps: [{ done: { return: "ok" }}] }`), diff `workflows list --location=us-central1 --page-size=1 --format=json` and `workflows describe wf-$RUN_ID --location=us-central1`, run `workflows run wf-$RUN_ID --location=us-central1`, diff `workflows executions list wf-$RUN_ID --location=us-central1 --format=json`, **Immediate Cleanup:** `gcloud workflows delete wf-$RUN_ID --location=us-central1 --quiet`.
2. **Cloud Tasks:** Create queue `q-$RUN_ID` (`--location=us-central1`), diff `tasks queues list --location=us-central1` and `tasks queues describe q-$RUN_ID --location=us-central1`, **Immediate Cleanup:** `gcloud tasks queues delete q-$RUN_ID --location=us-central1 --quiet`.
3. **Cloud Scheduler:** Create paused HTTP job `job-$RUN_ID` (`--location=us-central1 --schedule="0 0 1 1 *" --uri="https://example.com"`), diff `scheduler jobs list/describe`, test `gcloud-rs scheduler jobs pause`/`resume`, **Immediate Cleanup:** `gcloud scheduler jobs delete job-$RUN_ID --location=us-central1 --quiet`.

---

## Part 3: Mandatory Post-Run Zero-Resource Verification & Report

Run a full resource sweep across `$PROJECT_ID` and include the raw outputs proving **zero leftover billable resources (`$0.00` ongoing cost)**:
- `compute instances list`, `compute disks list`, `compute addresses list`
- `storage buckets list`
- `run services list`
- `artifacts repositories list`
- `secrets list`
- `pubsub topics list`, `pubsub subscriptions list`
- `workflows list --location=us-central1`, `tasks queues list --location=us-central1`, `scheduler jobs list --location=us-central1`
- `iam service-accounts list` (must contain no `$RUN_ID` SAs)

Return a concise Markdown Discrepancy Report matching the Round-1 format:
1. Executive Summary table (Exact / Stderr-Only / Stdout-Diff / Exit-Mismatch / Speedup).
2. Round-1 Fix Verification checklist (pass/fail for each of the 7 items from Round 1).
3. Any newly discovered discrepancies (**High** / **Medium** / **Low**) with exact repro commands and `PY` vs `RS` diffs.
4. Post-run Cleanup Verification Audit output.
