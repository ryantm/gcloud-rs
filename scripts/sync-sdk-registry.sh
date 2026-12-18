#!/usr/bin/env bash
set -euo pipefail

# Syncs gcloud-rs compiled declarative YAML & API registry against the installed
# upstream Google Cloud SDK and produces a structured diff + Markdown changelog.
#
# Usage:
#   ./scripts/sync-sdk-registry.sh [--sdk-root <DIR>] [--out-dir <TMP_DIR>]

SDK_ROOT=""
OUT_DIR="/tmp/gcloud-sdk-sync"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --sdk-root) SDK_ROOT="$2"; shift 2 ;;
    --out-dir)  OUT_DIR="$2"; shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 2 ;;
  esac
done

if [[ -z "$SDK_ROOT" ]]; then
  SDK_ROOT="$(gcloud info --format='value(installation.sdk_root)')"
fi

mkdir -p "$OUT_DIR"

COMPILER="./target/release/gcloud-sdk-compiler"
if [[ ! -x "$COMPILER" ]]; then
  cargo build --release -p gcloud-sdk-compiler
fi

cp registry/compiled/gcloud-registry.bin.zst "$OUT_DIR/prev-registry.bin.zst"
cp registry/compiled/summary.json "$OUT_DIR/prev-summary.json"

"$COMPILER" compile \
  --sdk-root "$SDK_ROOT" \
  --out registry/compiled/gcloud-registry.bin.zst \
  --summary registry/compiled/summary.json

"$COMPILER" diff \
  --old "$OUT_DIR/prev-registry.bin.zst" \
  --new registry/compiled/gcloud-registry.bin.zst > "$OUT_DIR/sdk-diff.json"

python3 - "$OUT_DIR/prev-summary.json" "registry/compiled/summary.json" "$OUT_DIR/sdk-diff.json" "$OUT_DIR/pr-body.md" <<'PY'
import json, sys

prev_s = json.load(open(sys.argv[1]))
new_s = json.load(open(sys.argv[2]))
diff = json.load(open(sys.argv[3]))
out_path = sys.argv[4]

def delta(k):
    d = new_s.get(k, 0) - prev_s.get(k, 0)
    if d > 0: return f"+{d}"
    return str(d)

def fmt_list(items, limit=40):
    if not items:
        return "_None_"
    shown = [f"- `{x}`" for x in items[:limit]]
    if len(items) > limit:
        shown.append(f"- _...and {len(items) - limit} more_")
    return "\n".join(shown)

lines = [
    f"## Automated Upstream Google Cloud SDK YAML & API Registry Sync",
    "",
    f"- **Previous SDK**: `{diff['old_version']}`",
    f"- **New SDK**: `{diff['new_version']}`",
    "",
    "### Registry Stats",
    "",
    "| Metric | Previous | New | Delta |",
    "|---|---:|---:|---:|",
]
for key, label in [
    ("total_apis", "Google Cloud APIs"),
    ("total_api_versions", "API Versions"),
    ("total_api_methods", "API Methods"),
    ("total_collections", "Resource Collections"),
    ("total_resource_specs", "Resource Specs"),
    ("total_declarative_commands", "Declarative YAML Commands"),
    ("total_synthesized_python_commands", "Synthesized Python Commands"),
    ("total_command_groups", "Command Groups"),
]:
    lines.append(f"| {label} | {prev_s.get(key, 0)} | {new_s.get(key, 0)} | {delta(key)} |")

lines += [
    "",
    "### Upstream Surface Changes",
    "",
    f"- **Added APIs**: {len(diff['added_apis'])}",
    f"- **Removed APIs**: {len(diff['removed_apis'])}",
    f"- **Added Commands**: {len(diff['added_commands'])}",
    f"- **Modified Commands (YAML/flags/tracks)**: {len(diff['modified_commands'])}",
    f"- **Removed Commands**: {len(diff['removed_commands'])}",
    "",
]

for title, key in [
    ("Added APIs", "added_apis"),
    ("Removed APIs", "removed_apis"),
    ("Added Commands", "added_commands"),
    ("Modified Commands", "modified_commands"),
    ("Removed Commands", "removed_commands"),
]:
    if diff[key]:
        lines += [
            f"<details><summary>{title} ({len(diff[key])})</summary>",
            "",
            fmt_list(diff[key]),
            "",
            "</details>",
            "",
        ]

with open(out_path, "w") as f:
    f.write("\n".join(lines) + "\n")
print(f"Wrote sync changelog to {out_path} ({diff['old_version']} -> {diff['new_version']})")
PY
