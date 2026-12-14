#!/usr/bin/env bash
# Run every test suite of Accord: Rust and UI (Node).
set -euo pipefail
cd "$(dirname "$0")/.."

cargo test --workspace
node crates/accord/ui/tests/analyse.test.js
node crates/accord/ui/linter.js --selftest
node crates/accord/ui/tests/csv.test.js
node crates/accord/ui/tests/data.test.js
node crates/accord/ui/tests/static.test.js
echo "all checks passed"
