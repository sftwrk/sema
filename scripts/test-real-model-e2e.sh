#!/usr/bin/env bash
# Conditional release gate for a locally cached GGUF. Downloads nothing.
set -euo pipefail

cd "$(dirname "$0")/.."

BINARY="${SEMA_REAL_MODEL_BINARY:-target/release/sema}"
GGUF="${SEMA_REAL_MODEL_GGUF:-models/tinyllama-1.1b-chat.Q4_K_M.gguf}"
TOKENIZER="${SEMA_REAL_MODEL_TOKENIZER:-models/tinyllama-tokenizer.json}"
MANIFEST="${SEMA_REAL_MODEL_MANIFEST:-packaging/models/manifest-v1.json}"
# Python runs only from a venv: PYTHON, else the checkout's .venv.
PYTHON="${PYTHON:-.venv/bin/python}"

for path in "$BINARY" "$GGUF" "$TOKENIZER" "$MANIFEST"; do
  if [ ! -f "$path" ]; then
    echo "[real-model-e2e] required local artifact missing: $path" >&2
    exit 2
  fi
done
if [ ! -x "$BINARY" ]; then
  echo "[real-model-e2e] binary is not executable: $BINARY" >&2
  exit 2
fi
if [ ! -x "$PYTHON" ]; then
  echo "[real-model-e2e] no venv Python at $PYTHON; create .venv (python3 -m venv .venv) or set PYTHON" >&2
  exit 2
fi

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

now() {
  perl -MTime::HiRes=time -e 'printf "%.6f", time'
}

elapsed() {
  awk -v start="$1" -v end="$2" 'BEGIN { printf "%.3f", end - start }'
}

stage_artifact() {
  local source_path="$1"
  local destination_path="$2"
  if ! ln "$source_path" "$destination_path" 2>/dev/null; then
    cp "$source_path" "$destination_path"
  fi
}

stage_bundle() {
  local project="$1"
  "$PYTHON" scripts/install_models.py \
    --manifest "$MANIFEST" \
    --root "$project" \
    --offline \
    --source-dir "$MODEL_SOURCE_DIR" \
    --write-config
}

WORK="$(mktemp -d "${TMPDIR:-/tmp}/sema-real-model-e2e.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
MODEL_SOURCE_DIR="$WORK/release-media"
mkdir "$MODEL_SOURCE_DIR"
GGUF_TARGET="$(PYTHONPATH=scripts "$PYTHON" -c \
  'import install_models as m,sys; d=m.load_manifest(sys.argv[1]); print(next(a["target"] for a in d["artifacts"] if a["config_key"]=="generate"))' \
  "$MANIFEST")"
TOKENIZER_TARGET="$(PYTHONPATH=scripts "$PYTHON" -c \
  'import install_models as m,sys; d=m.load_manifest(sys.argv[1]); print(next(a["target"] for a in d["artifacts"] if a["config_key"]=="tokenizer"))' \
  "$MANIFEST")"
GGUF_ABS="$(cd "$(dirname "$GGUF")" && pwd)/$(basename "$GGUF")"
TOKENIZER_ABS="$(cd "$(dirname "$TOKENIZER")" && pwd)/$(basename "$TOKENIZER")"
stage_artifact "$GGUF_ABS" "$MODEL_SOURCE_DIR/$GGUF_TARGET"
stage_artifact "$TOKENIZER_ABS" "$MODEL_SOURCE_DIR/$TOKENIZER_TARGET"


echo "[real-model-e2e] sema=$($BINARY --version)"
echo "[real-model-e2e] binary=$(file "$BINARY")"
echo "[real-model-e2e] gguf_sha256=$(sha256 "$GGUF") bytes=$(wc -c < "$GGUF" | tr -d ' ')"
echo "[real-model-e2e] tokenizer_sha256=$(sha256 "$TOKENIZER") bytes=$(wc -c < "$TOKENIZER" | tr -d ' ')"

for run in 1 2; do
  start="$(now)"
  "$BINARY" infer \
    --gguf "$GGUF" \
    --tokenizer "$TOKENIZER" \
    --prompt "The capital of France is" \
    --max 8 \
    --temp 0 \
    --seed 42 \
    >"$WORK/infer-$run.out" 2>"$WORK/infer-$run.err"
  end="$(now)"
  echo "[real-model-e2e] infer_run_${run}_seconds=$(elapsed "$start" "$end")"
  grep -E 'GGUF v[23].*device (metal-gpu|cpu)' "$WORK/infer-$run.err"
done
cmp "$WORK/infer-1.out" "$WORK/infer-2.out"

mkdir -p "$WORK/project/src"
stage_bundle "$WORK/project"
printf 'def main() -> None !{model.invoke, model.load}:\n    print(generate("The capital of France is", 8))\n' \
  >"$WORK/project/src/main.sema"

"$BINARY" check "$WORK/project" >"$WORK/check.out" 2>"$WORK/check.err"
SEMA_STRICT=1 "$BINARY" run "$WORK/project" >"$WORK/runtime.out" 2>"$WORK/runtime.err"
cmp "$WORK/infer-1.out" "$WORK/runtime.out"
grep -E 'real model loaded on (metal-gpu|cpu)' "$WORK/runtime.err"

if "$BINARY" infer --gguf "$WORK/missing.gguf" --tokenizer "$TOKENIZER" \
  >"$WORK/missing.out" 2>"$WORK/missing.err"; then
  echo "[real-model-e2e] missing GGUF unexpectedly succeeded" >&2
  exit 1
fi
grep 'ModelNotFound:' "$WORK/missing.err"

printf 'not-gguf' >"$WORK/corrupt.gguf"
if "$BINARY" infer --gguf "$WORK/corrupt.gguf" --tokenizer "$TOKENIZER" \
  >"$WORK/corrupt.out" 2>"$WORK/corrupt.err"; then
  echo "[real-model-e2e] corrupt GGUF unexpectedly succeeded" >&2
  exit 1
fi
grep 'ModelCorrupt:' "$WORK/corrupt.err"

if "$BINARY" infer --gguf "$GGUF" --tokenizer "$TOKENIZER" --max 65537 \
  >"$WORK/resource.out" 2>"$WORK/resource.err"; then
  echo "[real-model-e2e] oversized token request unexpectedly succeeded" >&2
  exit 1
fi
grep 'ModelResourceError:' "$WORK/resource.err"

mkdir -p "$WORK/resource-project/src"
stage_bundle "$WORK/resource-project"
printf 'def main() -> str !{model.invoke, model.load}:\n    return generate("hello", 65537)\n' \
  >"$WORK/resource-project/src/main.sema"
if SEMA_STRICT=1 "$BINARY" run "$WORK/resource-project" \
  >"$WORK/runtime-resource.out" 2>"$WORK/runtime-resource.err"; then
  echo "[real-model-e2e] oversized Sema generation unexpectedly succeeded" >&2
  exit 1
fi
grep 'ModelResourceError:' "$WORK/runtime-resource.err"

mkdir -p "$WORK/missing-project/src"
stage_artifact "$TOKENIZER_ABS" "$WORK/missing-project/tokenizer.json"
printf 'def main() -> str !{}:\n    return "unreachable"\n' >"$WORK/missing-project/src/main.sema"
printf '[models]\nbundle = "models/bundles/missing/manifest.json"\n' \
  >"$WORK/missing-project/sema.toml"
if SEMA_STRICT=1 "$BINARY" run "$WORK/missing-project" \
  >"$WORK/config.out" 2>"$WORK/config.err"; then
  echo "[real-model-e2e] invalid configured model unexpectedly fell back" >&2
  exit 1
fi
grep 'ModelNotFound:' "$WORK/config.err"

echo "[real-model-e2e] PASS: public infer + runtime config seam are deterministic and fail closed"
