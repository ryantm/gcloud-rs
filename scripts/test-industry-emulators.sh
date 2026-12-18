#!/usr/bin/env bash
# Head-to-head differential parity suite comparing upstream Python `gcloud` vs `gcloud-rs`
# against 4 independent industry GCP mock/emulator servers:
#   1. fsouza/fake-gcs-server          (Cloud Storage + gsutil)
#   2. Google Cloud pubsub-emulator    (Cloud Pub/Sub)
#   3. Google Cloud spanner-emulator   (Cloud Spanner)
#   4. goccy/bigquery-emulator         (BigQuery / bq ZetaSQL)
#
# Usage:
#   ./scripts/test-industry-emulators.sh [path/to/gcloud-rs]
#
# Environment: expects `gcloud`, `fake-gcs-server`, `bigquery-emulator`, `java`, `curl`,
# and `google-cloud-sdk` with `pubsub-emulator` & `cloud-spanner-emulator` components in PATH
# (or invoke via nix shell — see docs/REAL_API_AGENT_TEST_PLANS.md).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
RS="${1:-$REPO_ROOT/target/release/gcloud-rs}"

if [[ ! -x "$RS" ]]; then
  echo "ERROR: gcloud-rs binary not found or not executable at: $RS" >&2
  exit 1
fi

TMP_ROOT="$(mktemp -d -t gcloud-rs-emulators.XXXXXX)"
PIDS=()
cleanup() {
  for pid in "${PIDS[@]:-}"; do
    pkill -P "$pid" 2>/dev/null || true
    kill "$pid" 2>/dev/null || true
  done
  pkill -f "[c]loud_spanner_emulator.*19019" 2>/dev/null || true
  pkill -f "[c]loud_spanner_emulator.*19029" 2>/dev/null || true
  rm -rf "$TMP_ROOT"
}
trap cleanup EXIT

PASS=0
FAIL=0
TOTAL_PY_MS=0
TOTAL_RS_MS=0

now_ms() {
  date +%s%3N
}

diff_cmd() {
  local label="$1"
  shift
  local py_out="$TMP_ROOT/py.out" py_err="$TMP_ROOT/py.err"
  local rs_out="$TMP_ROOT/rs.out" rs_err="$TMP_ROOT/rs.err"
  local py_rc=0 rs_rc=0

  local t0 t1 py_ms rs_ms
  t0="$(now_ms)"
  gcloud "$@" >"$py_out" 2>"$py_err" || py_rc=$?
  t1="$(now_ms)"
  py_ms=$((t1 - t0))

  t0="$(now_ms)"
  "$RS" "$@" >"$rs_out" 2>"$rs_err" || rs_rc=$?
  t1="$(now_ms)"
  rs_ms=$((t1 - t0))

  TOTAL_PY_MS=$((TOTAL_PY_MS + py_ms))
  TOTAL_RS_MS=$((TOTAL_RS_MS + rs_ms))

  local speedup="n/a"
  if (( rs_ms > 0 )); then
    speedup="$(awk -v p="$py_ms" -v r="$rs_ms" 'BEGIN { printf "%.1fx", p / r }')"
  fi

  local ok=1
  if (( py_rc != rs_rc )); then
    ok=0
  fi
  if ! diff -u "$py_out" "$rs_out" >/dev/null 2>&1; then
    ok=0
  fi
  if ! diff -u "$py_err" "$rs_err" >/dev/null 2>&1; then
    ok=0
  fi

  if (( ok == 1 )); then
    PASS=$((PASS + 1))
    printf "  [PASS] %-56s py=%4dms rs=%3dms (%s)\n" "$label" "$py_ms" "$rs_ms" "$speedup"
  else
    FAIL=$((FAIL + 1))
    printf "  [FAIL] %-56s py_rc=%d rs_rc=%d\n" "$label" "$py_rc" "$rs_rc"
    if ! diff -u "$py_out" "$rs_out" >/dev/null 2>&1; then
      echo "    --- stdout diff (py vs rs) ---"
      (diff -u "$py_out" "$rs_out" || true) | head -n 40 | sed 's/^/    /'
    fi
    if ! diff -u "$py_err" "$rs_err" >/dev/null 2>&1; then
      echo "    --- stderr diff (py vs rs) ---"
      (diff -u "$py_err" "$rs_err" || true) | head -n 20 | sed 's/^/    /'
    fi
  fi
}

export CLOUDSDK_CONFIG="$TMP_ROOT/cfg"
mkdir -p "$CLOUDSDK_CONFIG"
export CLOUDSDK_CORE_PROJECT="emu-parity-proj"
export CLOUDSDK_AUTH_DISABLE_CREDENTIALS="true"

# ==============================================================================
# 1. fsouza/fake-gcs-server (Cloud Storage + gsutil)
# ==============================================================================
if command -v fake-gcs-server >/dev/null 2>&1; then
  echo "=== [1/4] fsouza/fake-gcs-server (127.0.0.1:14449) ==="
  fake-gcs-server -scheme http -host 127.0.0.1 -port 14449 -backend memory \
    >"$TMP_ROOT/fake-gcs.log" 2>&1 &
  PIDS+=($!)
  for _ in $(seq 1 40); do
    curl -sf http://127.0.0.1:14449/storage/v1/b >/dev/null 2>&1 && break
    sleep 0.2
  done

  export CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE="http://127.0.0.1:14449/storage/v1/"
  gcloud storage buckets create gs://emu-b1 --location=us-central1 --quiet >/dev/null 2>&1
  "$RS" storage buckets create gs://emu-b2 --location=us-central1 --quiet >/dev/null 2>&1

  printf "hello from fake-gcs-server\n" >"$TMP_ROOT/hello.txt"
  curl -sf -X POST --data-binary @"$TMP_ROOT/hello.txt" \
    -H "Content-Type: text/plain" \
    "http://127.0.0.1:14449/upload/storage/v1/b/emu-b1/o?uploadType=media&name=dir/hello.txt" >/dev/null
  curl -sf -X POST --data-binary @"$TMP_ROOT/hello.txt" \
    -H "Content-Type: text/plain" \
    "http://127.0.0.1:14449/upload/storage/v1/b/emu-b1/o?uploadType=media&name=root.txt" >/dev/null

  diff_cmd "gcs: storage ls (all buckets)" storage ls
  diff_cmd "gcs: storage ls gs://emu-b1" storage ls gs://emu-b1
  diff_cmd "gcs: storage ls gs://emu-b1/dir/" storage ls gs://emu-b1/dir/
  diff_cmd "gcs: storage buckets list --format=json" storage buckets list --format=json
  diff_cmd "gcs: storage buckets list (default yaml)" storage buckets list
  diff_cmd "gcs: storage buckets describe gs://emu-b1 --format=json" storage buckets describe gs://emu-b1 --format=json
  diff_cmd "gcs: storage objects list gs://emu-b1 --format=json" storage objects list gs://emu-b1 --format=json
  diff_cmd "gcs: storage objects list gs://emu-b1/** --format=json" storage objects list 'gs://emu-b1/**' --format=json
  diff_cmd "gcs: storage objects describe --format=json" storage objects describe gs://emu-b1/dir/hello.txt --format=json
  diff_cmd "gcs: storage cat gs://emu-b1/dir/hello.txt" storage cat gs://emu-b1/dir/hello.txt

  # Cross-check gsutil multicall against fake-gcs-server
  gs_cat_out="$(STORAGE_EMULATOR_HOST="http://127.0.0.1:14449" "$RS" --multicall gsutil cat gs://emu-b1/dir/hello.txt)"
  if [[ "$gs_cat_out" == "hello from fake-gcs-server" ]]; then
    PASS=$((PASS + 1))
    printf "  [PASS] %-56s (STORAGE_EMULATOR_HOST)\n" "gcs: gsutil cat gs://emu-b1/dir/hello.txt"
  else
    FAIL=$((FAIL + 1))
    printf "  [FAIL] %-56s got=%q\n" "gcs: gsutil cat gs://emu-b1/dir/hello.txt" "$gs_cat_out"
  fi

  "$RS" storage rm gs://emu-b1/dir/hello.txt gs://emu-b1/root.txt --quiet >/dev/null 2>&1
  "$RS" storage buckets delete gs://emu-b1 gs://emu-b2 --quiet >/dev/null 2>&1
  diff_cmd "gcs: storage ls after delete (empty exit 1)" storage ls
  unset CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE
else
  echo "SKIP: fake-gcs-server not in PATH"
fi

# ==============================================================================
# 2. Official Google Cloud Pub/Sub Emulator
# ==============================================================================
if command -v java >/dev/null 2>&1; then
  echo "=== [2/4] Official Google Cloud Pub/Sub Emulator (127.0.0.1:18089) ==="
  gcloud beta emulators pubsub start --host-port=127.0.0.1:18089 \
    >"$TMP_ROOT/pubsub.log" 2>&1 &
  PIDS+=($!)
  for _ in $(seq 1 50); do
    curl -sf http://127.0.0.1:18089/ >/dev/null 2>&1 && break
    sleep 0.25
  done

  export CLOUDSDK_API_ENDPOINT_OVERRIDES_PUBSUB="http://127.0.0.1:18089/"
  gcloud pubsub topics create topic-py --quiet >/dev/null 2>&1
  "$RS" pubsub topics create topic-rs --quiet >/dev/null 2>&1

  diff_cmd "pubsub: topics list --format=json" pubsub topics list --format=json
  diff_cmd "pubsub: topics list (default yaml)" pubsub topics list
  diff_cmd "pubsub: topics describe topic-py --format=json" pubsub topics describe topic-py --format=json

  gcloud pubsub subscriptions create sub-py --topic=topic-py --quiet >/dev/null 2>&1
  "$RS" pubsub subscriptions create sub-rs --topic=topic-rs --quiet >/dev/null 2>&1

  diff_cmd "pubsub: subscriptions list --format=json" pubsub subscriptions list --format=json
  diff_cmd "pubsub: subscriptions list (default yaml)" pubsub subscriptions list
  diff_cmd "pubsub: subscriptions describe sub-rs --format=json" pubsub subscriptions describe sub-rs --format=json

  # Cross-client interop: Rust publishes -> Python pulls; Python publishes -> Rust pulls
  "$RS" pubsub topics publish topic-py --message="interop-rs-to-py" --attribute=origin=rust --quiet >/dev/null 2>&1
  py_pull="$(gcloud pubsub subscriptions pull sub-py --auto-ack --format='value(message.data.decode(base64))')"
  gcloud pubsub topics publish topic-rs --message="interop-py-to-rs" --attribute=origin=python --quiet >/dev/null 2>&1
  rs_pull="$("$RS" pubsub subscriptions pull sub-rs --auto-ack --format='value(message.data.decode(base64))')"
  if [[ "$py_pull" == "interop-rs-to-py" && "$rs_pull" == "interop-py-to-rs" ]]; then
    PASS=$((PASS + 1))
    printf "  [PASS] %-56s (bi-directional)\n" "pubsub: publish <-> pull --auto-ack interop"
  else
    FAIL=$((FAIL + 1))
    printf "  [FAIL] %-56s py_pull=%q rs_pull=%q\n" "pubsub: publish <-> pull --auto-ack interop" "$py_pull" "$rs_pull"
  fi

  "$RS" pubsub subscriptions delete sub-py sub-rs --quiet >/dev/null 2>&1
  "$RS" pubsub topics delete topic-py topic-rs --quiet >/dev/null 2>&1
  diff_cmd "pubsub: topics list after delete (empty)" pubsub topics list --format=json
  unset CLOUDSDK_API_ENDPOINT_OVERRIDES_PUBSUB
else
  echo "SKIP: java not in PATH (needed for pubsub-emulator)"
fi

# ==============================================================================
# 3. Official Google Cloud Spanner Emulator
# ==============================================================================
echo "=== [3/4] Official Google Cloud Spanner Emulator (127.0.0.1:19029) ==="
if gcloud emulators spanner start --host-port=127.0.0.1:19019 --rest-port=19029 \
    >"$TMP_ROOT/spanner.log" 2>&1 & then
  SP_PID=$!
  PIDS+=("$SP_PID")
  SP_UP=0
  for _ in $(seq 1 40); do
    if curl -sf http://127.0.0.1:19029/v1/projects/test/instances >/dev/null 2>&1; then
      SP_UP=1
      break
    fi
    sleep 0.25
  done
  if (( SP_UP == 1 )); then
    export CLOUDSDK_API_ENDPOINT_OVERRIDES_SPANNER="http://127.0.0.1:19029/"
    diff_cmd "spanner: instance-configs list --format=json" spanner instance-configs list --format=json
    diff_cmd "spanner: instance-configs list (default table)" spanner instance-configs list

    gcloud spanner instances create inst-py --config=emulator-config --description="Py Inst" --nodes=1 --quiet >/dev/null 2>&1
    "$RS" spanner instances create inst-rs --config=emulator-config --description="Rs Inst" --nodes=1 --quiet >/dev/null 2>&1

    diff_cmd "spanner: instances list --format=json" spanner instances list --format=json
    diff_cmd "spanner: instances list (default table)" spanner instances list
    diff_cmd "spanner: instances describe inst-rs --format=json" spanner instances describe inst-rs --format=json

    gcloud spanner databases create db-py --instance=inst-py --quiet >/dev/null 2>&1
    "$RS" spanner databases create db-rs --instance=inst-rs --quiet >/dev/null 2>&1

    diff_cmd "spanner: databases list --format=json" spanner databases list --instance=inst-rs --format=json
    diff_cmd "spanner: databases list (default table)" spanner databases list --instance=inst-rs
    diff_cmd "spanner: databases describe db-rs --format=json" spanner databases describe db-rs --instance=inst-rs --format=json

    "$RS" spanner databases delete db-py --instance=inst-py --quiet >/dev/null 2>&1
    "$RS" spanner databases delete db-rs --instance=inst-rs --quiet >/dev/null 2>&1
    "$RS" spanner instances delete inst-py --quiet >/dev/null 2>&1
    "$RS" spanner instances delete inst-rs --quiet >/dev/null 2>&1
    diff_cmd "spanner: instances list after delete (empty)" spanner instances list --format=json
    unset CLOUDSDK_API_ENDPOINT_OVERRIDES_SPANNER
  else
    echo "SKIP: cloud-spanner-emulator failed to start (check component)"
  fi
fi

# ==============================================================================
# 4. goccy/bigquery-emulator (ZetaSQL BigQuery server)
# ==============================================================================
if command -v bigquery-emulator >/dev/null 2>&1; then
  echo "=== [4/4] goccy/bigquery-emulator (127.0.0.1:19059) ==="
  bigquery-emulator --project=emu-parity-proj --port=19059 --grpc-port=19069 \
    >"$TMP_ROOT/bq.log" 2>&1 &
  PIDS+=($!)
  for _ in $(seq 1 40); do
    curl -sf http://127.0.0.1:19059/bigquery/v2/projects/emu-parity-proj/datasets >/dev/null 2>&1 && break
    sleep 0.25
  done

  export BIGQUERY_EMULATOR_HOST="http://127.0.0.1:19059"
  "$RS" --multicall bq mk --dataset emu-parity-proj:emu_ds >/dev/null 2>&1
  bq_ls="$("$RS" --multicall bq ls --format=json emu-parity-proj:)"
  bq_q="$("$RS" --multicall bq query --use_legacy_sql=false --format=json "SELECT 1 + 1 AS answer, 'hello' AS greeting")"
  "$RS" --multicall bq rm -f -d emu-parity-proj:emu_ds >/dev/null 2>&1
  if grep -q '"emu_ds"' <<<"$bq_ls" && grep -q '"answer"' <<<"$bq_q" && grep -q '"hello"' <<<"$bq_q"; then
    PASS=$((PASS + 1))
    printf "  [PASS] %-56s (ZetaSQL mk/ls/query/rm)\n" "bq: bigquery-emulator full lifecycle"
  else
    FAIL=$((FAIL + 1))
    printf "  [FAIL] %-56s ls=%s q=%s\n" "bq: bigquery-emulator full lifecycle" "$bq_ls" "$bq_q"
  fi
  unset BIGQUERY_EMULATOR_HOST
else
  echo "SKIP: bigquery-emulator not in PATH"
fi

echo ""
echo "================================================================================"
AVG_SPEEDUP="n/a"
if (( TOTAL_RS_MS > 0 )); then
  AVG_SPEEDUP="$(awk -v p="$TOTAL_PY_MS" -v r="$TOTAL_RS_MS" 'BEGIN { printf "%.1fx", p / r }')"
fi
echo "Industry Emulator Parity Summary: PASS=$PASS FAIL=$FAIL (py_total=${TOTAL_PY_MS}ms rs_total=${TOTAL_RS_MS}ms speedup=${AVG_SPEEDUP})"
echo "================================================================================"
(( FAIL == 0 ))
