#!/usr/bin/env bash
# Execute every runnable example through the exact release CLI.
set -euo pipefail

cd "$(dirname "$0")/.."

binary="${SEMA_RELEASE_BINARY:-target/release/sema}"
case "$binary" in
  /*) ;;
  *) binary="$PWD/$binary" ;;
esac
[ -x "$binary" ] || {
  echo "release-example gate: executable not found: $binary" >&2
  exit 2
}

work="$(mktemp -d "${TMPDIR:-/tmp}/sema-release-examples.XXXXXX")"
trap 'rm -rf "$work"' EXIT
projects="$work/projects.txt"
find examples -type f -path '*/src/main.sema' -print \
  | sed 's#/src/main.sema$##' \
  | LC_ALL=C sort >"$projects"

expected=36
count="$(wc -l <"$projects" | tr -d ' ')"
[ "$count" -eq "$expected" ] || {
  echo "release-example gate: expected $expected runnable examples, found $count" >&2
  exit 2
}

export PYTHONDONTWRITEBYTECODE=1
export SEMA_DETERMINISTIC=1
while IFS= read -r project; do
  name="${project#examples/}"
  isolated="$work/project/$project"
  mkdir -p "$isolated"
  cp -R "$project/." "$isolated/"
  rm -rf "$isolated/.sema" "$isolated/__pycache__"
  echo "[release-example] $name"
  if ! check_output="$("$binary" check "$isolated" 2>&1)"; then
    echo "$check_output" >&2
    exit 1
  fi
  [ "$check_output" = "[sema] check: no problems found" ] || {
    echo "release-example gate: $name emitted check diagnostics" >&2
    echo "$check_output" >&2
    exit 1
  }
  SEMA_STRICT=1 "$binary" run "$isolated"
  grade=silver
  if grep -R -q -x 'assure gold' "$isolated/src"; then
    grade=gold
  fi
  SEMA_STRICT=1 "$binary" assure "$isolated" --grade "$grade"
done <"$projects"

echo "release-example gate: PASS ($count projects)"
