#!/usr/bin/env bash
# Build the in-process Sema Node addon (INTEROP §5). Usage: build-node.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
( cd crates/sema-node && cargo build --release )
cp crates/sema-node/target/release/libsema_node.dylib experiments/interop/node/sema.node 2>/dev/null \
  || cp crates/sema-node/target/release/libsema_node.so experiments/interop/node/sema.node
echo "built experiments/interop/node/sema.node"
node experiments/interop/node/demo.mjs
