#!/usr/bin/env bash
# Transactional source-installer acceptance without rebuilding the workspace.
set -euo pipefail
cd "$(dirname "$0")/.."

BINARY="${SEMA_INSTALL_TEST_BINARY:-target/release/sema}"
[ -x "$BINARY" ] || {
  echo "set SEMA_INSTALL_TEST_BINARY to a verified sema executable" >&2
  exit 2
}

ROOT="$(mktemp -d "${TMPDIR:-/tmp}/sema-install-test.XXXXXX")"
trap 'rm -rf "$ROOT"' EXIT

assert_clean() {
  for residue in "$1"/.sema-install.* "$1"/.sema-previous.* \
    "$1"/.sema-recovery-stage.* "$1"/.sema-rollback.*; do
    [ ! -e "$residue" ] || { echo "installer residue: $residue" >&2; exit 1; }
  done
}

bash -n scripts/install.sh

FRESH="$ROOT/fresh"
mkdir -p "$FRESH"
cp "$BINARY" "$FRESH/sema.previous"
scripts/install.sh --rollback --prefix "$FRESH" >/dev/null
[ -x "$FRESH/sema" ] && [ ! -e "$FRESH/sema.previous" ]
"$FRESH/sema" --version >/dev/null
assert_clean "$FRESH"

SWAP="$ROOT/swap"
mkdir -p "$SWAP"
cp "$BINARY" "$SWAP/sema"
printf 'current-generation' >>"$SWAP/sema"
cp "$BINARY" "$SWAP/sema.previous"
printf 'previous-generation' >>"$SWAP/sema.previous"
cp "$SWAP/sema" "$ROOT/expected-current"
cp "$SWAP/sema.previous" "$ROOT/expected-previous"
scripts/install.sh --rollback --prefix "$SWAP" >/dev/null
[ -x "$SWAP/sema" ] && [ -x "$SWAP/sema.previous" ]
cmp -s "$ROOT/expected-previous" "$SWAP/sema"
cmp -s "$ROOT/expected-current" "$SWAP/sema.previous"
"$SWAP/sema" --version >/dev/null
"$SWAP/sema.previous" --version >/dev/null
assert_clean "$SWAP"

set +e
scripts/install.sh --features >/dev/null 2>&1
MISSING_VALUE=$?
scripts/install.sh --rollback --offline --prefix "$SWAP" >/dev/null 2>&1
CONFLICT=$?
scripts/install.sh --with-models --prefix "$SWAP" >/dev/null 2>&1
UNPINNED_MODELS=$?
set -e
[ "$MISSING_VALUE" -eq 2 ] && [ "$CONFLICT" -eq 2 ] && [ "$UNPINNED_MODELS" -eq 2 ]

FAKE_BIN="$ROOT/fake-bin"
TARGET="$ROOT/target-arm64-path-does-not-prove-architecture"
CARGO_ARGS="$ROOT/cargo-args.txt"
case "$(file -b -- "$BINARY")" in
  Mach-O\ 64-bit\ executable\ arm64*) TEST_HOST_TRIPLE="aarch64-apple-darwin" ;;
  Mach-O\ 64-bit\ executable\ x86_64*) TEST_HOST_TRIPLE="x86_64-apple-darwin" ;;
  ELF\ 64-bit\ LSB*ARM\ aarch64*) TEST_HOST_TRIPLE="aarch64-unknown-linux-gnu" ;;
  ELF\ 64-bit\ LSB*x86-64*) TEST_HOST_TRIPLE="x86_64-unknown-linux-gnu" ;;
  *) echo "unsupported installer test binary architecture" >&2; exit 2 ;;
esac
mkdir -p "$FAKE_BIN" "$TARGET/$TEST_HOST_TRIPLE/release"
cat >"$FAKE_BIN/cargo" <<'SH'
#!/usr/bin/env bash
if [ "${1:-}" = "-vV" ]; then
  printf 'host: %s\n' "$TEST_HOST_TRIPLE"
  exit 0
fi
printf '%s\n' "$*" >"$CARGO_ARGS_FILE"
SH
chmod 0755 "$FAKE_BIN/cargo"
cp "$BINARY" "$TARGET/$TEST_HOST_TRIPLE/release/sema"

FRESH_INSTALL="$ROOT/fresh-install"
PATH="$FAKE_BIN:$PATH" CARGO_ARGS_FILE="$CARGO_ARGS" CARGO_TARGET_DIR="$TARGET" \
  TEST_HOST_TRIPLE="$TEST_HOST_TRIPLE" \
  scripts/install.sh --offline --prefix "$FRESH_INSTALL" >/dev/null
cmp -s "$BINARY" "$FRESH_INSTALL/sema"
case " $(cat "$CARGO_ARGS") " in
  *" --release --locked --offline -p sema-cli --target $TEST_HOST_TRIPLE "*) ;;
  *) echo "installer did not use the locked offline Cargo contract" >&2; exit 1 ;;
esac
assert_clean "$FRESH_INSTALL"

REPLACE="$ROOT/replace"
mkdir -p "$REPLACE"
cp "$BINARY" "$REPLACE/sema"
printf 'old-install-marker' >>"$REPLACE/sema"
PATH="$FAKE_BIN:$PATH" CARGO_ARGS_FILE="$CARGO_ARGS" CARGO_TARGET_DIR="$TARGET" \
  TEST_HOST_TRIPLE="$TEST_HOST_TRIPLE" \
  scripts/install.sh --prefix "$REPLACE" >/dev/null
cmp -s "$BINARY" "$REPLACE/sema"
! cmp -s "$BINARY" "$REPLACE/sema.previous"
"$REPLACE/sema.previous" --version >/dev/null
assert_clean "$REPLACE"

BEFORE="$ROOT/live-before-failed-upgrade"
cp "$REPLACE/sema" "$BEFORE"
cp "$(type -P false)" "$TARGET/$TEST_HOST_TRIPLE/release/sema"
set +e
PATH="$FAKE_BIN:$PATH" CARGO_ARGS_FILE="$CARGO_ARGS" CARGO_TARGET_DIR="$TARGET" \
  TEST_HOST_TRIPLE="$TEST_HOST_TRIPLE" \
  scripts/install.sh --prefix "$REPLACE" >/dev/null 2>&1
FAILED_UPGRADE=$?
set -e
[ "$FAILED_UPGRADE" -ne 0 ]
cmp -s "$BEFORE" "$REPLACE/sema"
"$REPLACE/sema" --version >/dev/null
assert_clean "$REPLACE"

SYMLINK_ROOT="$ROOT/symlink-root"
mkdir -p "$SYMLINK_ROOT/real-prefix"
cp "$BINARY" "$SYMLINK_ROOT/real-prefix/sema.previous"
ln -s "$SYMLINK_ROOT/real-prefix" "$SYMLINK_ROOT/prefix-link"
set +e
scripts/install.sh --rollback --prefix "$SYMLINK_ROOT/prefix-link" >/dev/null 2>&1
PREFIX_LINK_STATUS=$?
rm "$SYMLINK_ROOT/real-prefix/sema.previous"
ln -s "$BINARY" "$SYMLINK_ROOT/real-prefix/sema.previous"
scripts/install.sh --rollback --prefix "$SYMLINK_ROOT/real-prefix" >/dev/null 2>&1
BACKUP_LINK_STATUS=$?
set -e
[ "$PREFIX_LINK_STATUS" -ne 0 ] && [ "$BACKUP_LINK_STATUS" -ne 0 ]
[ ! -e "$SYMLINK_ROOT/real-prefix/sema" ]

ATOMIC_RECOVERY="$ROOT/atomic-recovery"
FAIL_INSTALL_BIN="$ROOT/fail-install-bin"
mkdir -p "$ATOMIC_RECOVERY" "$FAIL_INSTALL_BIN"
cp "$BINARY" "$ATOMIC_RECOVERY/sema"
printf 'atomic-current' >>"$ATOMIC_RECOVERY/sema"
cp "$BINARY" "$ATOMIC_RECOVERY/sema.previous"
printf 'atomic-previous' >>"$ATOMIC_RECOVERY/sema.previous"
cp "$ATOMIC_RECOVERY/sema" "$ROOT/expected-atomic-current"
cp "$ATOMIC_RECOVERY/sema.previous" "$ROOT/expected-atomic-previous"
REAL_INSTALL="$(command -v install)"
cat >"$FAIL_INSTALL_BIN/install" <<'SH'
#!/usr/bin/env bash
destination=""
for argument in "$@"; do
  destination="$argument"
done
case "$destination" in
  */.sema-recovery-stage.*)
    printf 'partial-recovery' >"$destination"
    exit 1
    ;;
esac
exec "$REAL_INSTALL" "$@"
SH
chmod 0755 "$FAIL_INSTALL_BIN/install"
set +e
PATH="$FAIL_INSTALL_BIN:$PATH" REAL_INSTALL="$REAL_INSTALL" \
  scripts/install.sh --rollback --prefix "$ATOMIC_RECOVERY" >/dev/null 2>&1
PARTIAL_RECOVERY_STATUS=$?
set -e
[ "$PARTIAL_RECOVERY_STATUS" -ne 0 ]
cmp -s "$ROOT/expected-atomic-current" "$ATOMIC_RECOVERY/sema"
cmp -s "$ROOT/expected-atomic-previous" "$ATOMIC_RECOVERY/sema.previous"
[ ! -e "$ATOMIC_RECOVERY/.sema-install.recovery" ]
assert_clean "$ATOMIC_RECOVERY"

INTERRUPTED="$ROOT/interrupted-rollback"
mkdir -p "$INTERRUPTED"
cp "$BINARY" "$INTERRUPTED/sema"
cp "$BINARY" "$INTERRUPTED/sema.previous"
printf 'older-generation' >>"$INTERRUPTED/sema.previous"
cp "$BINARY" "$INTERRUPTED/.sema-install.recovery"
printf 'interrupted-current-generation' >>"$INTERRUPTED/.sema-install.recovery"
cp "$INTERRUPTED/.sema-install.recovery" "$ROOT/expected-interrupted-current"
cp "$INTERRUPTED/sema" "$ROOT/expected-interrupted-new"
scripts/install.sh --rollback --prefix "$INTERRUPTED" >/dev/null
cmp -s "$ROOT/expected-interrupted-current" "$INTERRUPTED/sema"
cmp -s "$ROOT/expected-interrupted-new" "$INTERRUPTED/sema.previous"
assert_clean "$INTERRUPTED"

echo "source installer: install/replace/failure/rollback/symlink/argument gates passed"
