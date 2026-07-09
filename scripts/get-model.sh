#!/usr/bin/env bash
# Download a small GGUF model + tokenizer for the real inference backend (§5.33).
# Weights land in models/ (gitignored). Usage: scripts/get-model.sh
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p models

GGUF_URL="https://huggingface.co/TheBloke/TinyLlama-1.1B-Chat-v1.0-GGUF/resolve/main/tinyllama-1.1b-chat-v1.0.Q4_K_M.gguf"
TOK_URL="https://huggingface.co/TinyLlama/TinyLlama-1.1B-Chat-v1.0/resolve/main/tokenizer.json"

echo "Downloading TinyLlama-1.1B-Chat Q4_K_M GGUF (~669MB) ..."
curl -fSL -C - -o models/tinyllama-1.1b-chat.Q4_K_M.gguf "$GGUF_URL"
echo "Downloading tokenizer ..."
curl -fSL -o models/tinyllama-tokenizer.json "$TOK_URL"

echo "Done. Try:"
echo "  cargo build --release -p sema-cli --features real-model"
echo "  ./target/release/sema infer \\"
echo "     --gguf models/tinyllama-1.1b-chat.Q4_K_M.gguf \\"
echo "     --tokenizer models/tinyllama-tokenizer.json \\"
echo "     --prompt 'Name three primary colors.' --max 40"
