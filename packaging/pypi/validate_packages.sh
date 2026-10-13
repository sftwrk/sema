#!/bin/bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PYTHON="${PYTHON:-/opt/homebrew/opt/python@3.12/bin/python3.12}"
UV="${UV:-uv}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/uv-cache"
if [[ -x /opt/homebrew/bin/cargo ]]; then
    export PATH="/opt/homebrew/bin:$PATH"
fi

test "$($UV --version | awk '{print $2}')" = "0.9.17"
test "$($PYTHON -c 'import platform; print(platform.python_version())')" = "3.12.12"
test "$(cargo --version | awk '{print $2}')" = "1.98.0"
"$PYTHON" "$ROOT/packaging/pypi/sync_runtime_assets.py" --check
"$PYTHON" "$ROOT/packaging/pypi/sync_runtime_assets.py" --self-test-limit
PYTHONOPTIMIZE=1 "$PYTHON" "$ROOT/packaging/pypi/validate_packages.py" \
    --self-test-optimized
"$PYTHON" "$ROOT/packaging/pypi/validate_packages.py" --self-test-archive
"$PYTHON" "$ROOT/packaging/pypi/validate_packages.py" --self-test-sdist-graph
"$PYTHON" -W error::ResourceWarning -m unittest discover -s "$ROOT/packaging" \
    -p test_validate_packages.py

for project in packaging/pypi sdk/python crates/sema-py; do
    UV_CACHE_DIR="$WORK/uv-cache" "$UV" lock --check --offline \
        --project "$ROOT/$project" --python "$PYTHON"
done
"$PYTHON" "$ROOT/packaging/pypi/validate_packages.py"

if [[ "${1:-}" == "--locks-only" ]]; then
    exit 0
fi
test "$#" -eq 0

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$WORK/cargo-target}"
for item in "packaging/pypi:sema-lang" "sdk/python:sema-lang-sdk" \
    "crates/sema-py:sema-lang-native"; do
    project="${item%%:*}"
    name="${item##*:}"
    environment="$WORK/$name-build"
    artifacts="$WORK/$name-dist"
    direct_artifacts="$WORK/$name-direct-dist"
    source="$ROOT/$project"
    sdist_source="$source"
    if [[ "$name" == "sema-lang-sdk" ]]; then
        source="$WORK/sema-lang-sdk-source"
        sdist_source="$source"
        mkdir -p "$source/sema_lang_sdk"
        cp "$ROOT/sdk/python/pyproject.toml" "$ROOT/sdk/python/README.md" \
            "$ROOT/sdk/python/uv.lock" "$source/"
        cp "$ROOT/sdk/python/sema_lang_sdk/"*.py "$source/sema_lang_sdk/"
    else
        # Rust sdists are built from a copy laid out like the sdist itself so
        # the vendored [patch.crates-io] trees ship and resolve after extraction.
        sdist_source="$("$PYTHON" "$ROOT/packaging/pypi/validate_packages.py" \
            --stage-sdist-source "$name" "$WORK/$name-sdist-stage")"
    fi
    UV_CACHE_DIR="$WORK/uv-cache" UV_PROJECT_ENVIRONMENT="$environment" \
        "$UV" sync --locked --only-group build --no-install-project \
        --project "$ROOT/$project" --python "$PYTHON"
    build_log="$WORK/$name-build.log"
    if ! UV_CACHE_DIR="$WORK/uv-cache" "$UV" build --wheel --no-build-isolation \
        --python "$environment/bin/python" --out-dir "$direct_artifacts" \
        --no-create-gitignore "$source" >"$build_log" 2>&1; then
        cat "$build_log"
        exit 1
    fi
    if ! UV_CACHE_DIR="$WORK/uv-cache" "$UV" build --sdist --no-build-isolation \
        --python "$environment/bin/python" --out-dir "$artifacts" \
        --no-create-gitignore "$sdist_source" >>"$build_log" 2>&1; then
        cat "$build_log"
        exit 1
    fi
    sdists=("$artifacts/"*.tar.gz)
    test "${#sdists[@]}" -eq 1
    extracted="$WORK/$name-extracted"
    "$PYTHON" "$ROOT/packaging/pypi/validate_packages.py" --extract-sdist \
        "${sdists[0]}" "$extracted" "$name"
    extracted_source="$extracted/${name//-/_}-0.1.0"
    if [[ "$name" != "sema-lang-sdk" ]]; then
        "$PYTHON" "$ROOT/packaging/pypi/validate_packages.py" --verify-sdist-graph \
            "$extracted_source" "$name"
    fi
    if ! UV_CACHE_DIR="$WORK/uv-cache" "$UV" build --wheel --no-build-isolation \
        --python "$environment/bin/python" --out-dir "$artifacts" \
        --no-create-gitignore "$extracted_source" >>"$build_log" 2>&1; then
        cat "$build_log"
        exit 1
    fi
    cat "$build_log"
    if grep -Eiq 'SetuptoolsDeprecationWarning|License classifiers are deprecated|project\.license.*deprecated' \
        "$build_log"; then
        echo "python-packaging: deprecated Python license metadata detected"
        exit 1
    fi
    direct_wheels=("$direct_artifacts/"*.whl)
    rebuilt_wheels=("$artifacts/"*.whl)
    test "${#direct_wheels[@]}" -eq 1
    test "${#rebuilt_wheels[@]}" -eq 1
    "$PYTHON" "$ROOT/packaging/pypi/validate_packages.py" --compare-wheels \
        "${direct_wheels[0]}" "${rebuilt_wheels[0]}" "$name"
done
"$PYTHON" "$ROOT/packaging/pypi/validate_packages.py" --artifacts "$WORK"

for name in sema-lang sema-lang-sdk sema-lang-native; do
    wheels=("$WORK/$name-dist/"*.whl)
    test "${#wheels[@]}" -eq 1
    environment="$WORK/$name-smoke"
    UV_CACHE_DIR="$WORK/uv-cache" "$UV" venv --python "$PYTHON" "$environment"
    UV_CACHE_DIR="$WORK/uv-cache" "$UV" pip install --python "$environment/bin/python" \
        --no-index --no-deps "${wheels[0]}"
    if [[ "$name" == "sema-lang" ]]; then
        test "$($environment/bin/sema --version)" = "sema 0.1.0"
        echo "python-packaging: sema-lang clean console smoke valid"
    else
        "$environment/bin/python" "$ROOT/packaging/pypi/validate_packages.py" \
            --smoke "$name"
    fi
done
