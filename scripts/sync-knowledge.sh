#!/usr/bin/env bash
# Copy the data Accord embeds or tests against from a rulemap checkout.
# Usage: scripts/sync-knowledge.sh [path-to-rulemap-repo]   (default: ../sonar)
# Run `rulemap bundle` and `rulemap parity` there first: parity writes out/accord/ (see docs/knowledge-bundle.md).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# resolve the source before changing directory, so a relative path means what the caller meant
SRC="$(cd "${1:-$ROOT/../sonar}" && pwd)"
cd "$ROOT"
[ "$SRC" != "$ROOT" ] || { echo "source and destination are the same directory" >&2; exit 1; }

need() { [ -e "$SRC/$1" ] || { echo "missing in $SRC: $1" >&2; exit 1; }; }
for p in knowledge/bundle/accord-knowledge.json knowledge/bundle/accord-knowledge.schema.json \
         knowledge/i18n/search_eval.json knowledge/i18n/search_holdout.json \
         tests/fixtures/real tests/golden/boup__grpc_grpc.json \
         out/accord/parity out/accord/parity-extra out/accord/config-expected.json; do
  need "$p"
done

# never mirror an empty or partial golden set over ours (rsync --delete below)
n=$(find "$SRC/out/accord/parity" -mindepth 1 -maxdepth 1 -type d | wc -l)
[ "$n" -ge 70 ] || { echo "$SRC/out/accord/parity has only $n pairs; run rulemap parity first" >&2; exit 1; }

cp "$SRC"/knowledge/bundle/accord-knowledge.json "$SRC"/knowledge/bundle/accord-knowledge.schema.json knowledge/bundle/
cp "$SRC"/knowledge/i18n/search_eval.json "$SRC"/knowledge/i18n/search_holdout.json knowledge/i18n/
cp "$SRC"/tests/golden/boup__grpc_grpc.json tests/golden/
rsync -a --delete --exclude README.md "$SRC"/tests/fixtures/real/ tests/fixtures/real/
rsync -a --delete "$SRC"/out/accord/parity/ tests/parity/
rsync -a --delete "$SRC"/out/accord/parity-extra/ tests/parity-extra/
cp "$SRC"/out/accord/config-expected.json crates/accord-core/tests/fixtures/config/expected.json

echo "synced from $SRC; review with: git status && git diff --stat"
