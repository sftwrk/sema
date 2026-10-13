#!/usr/bin/env bash
# CLI and typed runtime are complementary evidence tiers over admitted inputs.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
binary="${SEMA_RELEASE_BINARY:-$root/target/release/sema}"
python="${SEMA_EXAMPLES_PYTHON:-${SEMA_PYTHON:-}}"
probe="${SEMA_EXAMPLES_RUNTIME_PROBE:?Set SEMA_EXAMPLES_RUNTIME_PROBE to the current examples_run Cargo test executable}"

if [[ -z "$python" || ! -x "$python" ]]; then
  echo "release-example gate: select a managed interpreter with SEMA_EXAMPLES_PYTHON" >&2
  exit 2
fi

exec "$python" "$root/scripts/examples_manifest.py" run --root "$root" \
  --binary "$binary" --runtime-probe "$probe" \
  --evidence "${SEMA_EXAMPLES_EVIDENCE:-$root/target/examples-gate-evidence.json}" "$@"
