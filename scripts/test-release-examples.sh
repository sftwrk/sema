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

expected=37
count="$(wc -l <"$projects" | tr -d ' ')"
[ "$count" -eq "$expected" ] || {
  echo "release-example gate: expected $expected runnable examples, found $count" >&2
  exit 2
}
platform="$(uname -s)"
case "$platform" in
  Darwin)
    c_source_rejection=""
    ;;
  Linux)
    c_source_rejection="C source compilation is only qualified on macOS"
    ;;
  MINGW* | MSYS* | CYGWIN* | Windows_NT)
    c_source_rejection="C ABI execution is disabled on Windows"
    ;;
  *)
    c_source_rejection="C ABI execution is unavailable on this platform"
    ;;
esac
executed=0
expected_platform_rejections=0
expected_profile_rejections=0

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
  if [ "$name" = "hybrid-interop" ] && [ -n "$c_source_rejection" ]; then
    if run_output="$(SEMA_STRICT=1 "$binary" run "$isolated" 2>&1)"; then
      echo "release-example gate: $name unexpectedly executed its unqualified C source bridge on $platform" >&2
      exit 1
    fi
    case "$run_output" in
      *"$c_source_rejection"*) ;;
      *)
        echo "release-example gate: $name did not report the expected $platform C source rejection" >&2
        echo "$run_output" >&2
        exit 1
        ;;
    esac
    if assure_output="$(SEMA_STRICT=1 "$binary" assure "$isolated" --grade gold 2>&1)"; then
      echo "release-example gate: $name assurance unexpectedly accepted its unqualified C source bridge on $platform" >&2
      exit 1
    fi
    case "$assure_output" in
      *"$c_source_rejection"*) ;;
      *)
        echo "release-example gate: $name assurance did not report the expected $platform C source rejection" >&2
        echo "$assure_output" >&2
        exit 1
        ;;
    esac
    expected_platform_rejections=$((expected_platform_rejections + 1))
    echo "[release-example] $name: expected C source rejection verified on $platform"
    continue
  fi
  if [ "$name" = "biological-computer" ]; then
    run_output="$(SEMA_STRICT=1 "$binary" run "$isolated" 2>&1)"
    case "$run_output" in
      *"phase=2 state=blocked reason=OpenMM is not installed in the selected Python environment"*) ;;
      *)
        echo "release-example gate: $name did not report the expected unqualified OpenMM profile" >&2
        echo "$run_output" >&2
        exit 1
        ;;
    esac
    if assure_output="$(SEMA_STRICT=1 "$binary" assure "$isolated" --grade silver 2>&1)"; then
      echo "release-example gate: $name assurance unexpectedly accepted unavailable scientific backends" >&2
      exit 1
    fi
    case "$assure_output" in
      *"tests: 11/11 passed"*"No module named 'openmm'"*) ;;
      *)
        echo "release-example gate: $name assurance did not report the expected OpenMM backend unavailability" >&2
        echo "$assure_output" >&2
        exit 1
        ;;
    esac
    expected_profile_rejections=$((expected_profile_rejections + 1))
    echo "[release-example] $name: expected unqualified scientific-profile rejection verified"
    continue
  fi
  SEMA_STRICT=1 "$binary" run "$isolated"
  grade=silver
  if grep -R -q -x 'assure gold' "$isolated/src"; then
    grade=gold
  fi
  SEMA_STRICT=1 "$binary" assure "$isolated" --grade "$grade"
  executed=$((executed + 1))
done <"$projects"

echo "release-example gate: PASS ($count projects checked; $executed executed; $expected_platform_rejections expected platform rejections; $expected_profile_rejections expected scientific-profile rejections)"
