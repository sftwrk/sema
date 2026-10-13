---
title: "Example release inventory"
description: "Canonical example, pilot, benchmark and SDK consumer lanes."
---

Generated from `scripts/examples-manifest.json`; a portable PASS is not full-release qualification. Required grade/lane values below are acceptance contracts, not fresh results.

| Entry | Classification | Required grade | Profile | Lane |
|---|---|---|---|---|
| [agent-research](/reference/examples-api/agent-research/) | example | silver | scripted-research-consumer | portable |
| [agent-scientific](/reference/examples-api/agent-scientific/) | example | silver | scripted-scientific-consumer | portable |
| [agent-software](/reference/examples-api/agent-software/) | example | silver | scripted-software-consumer | portable |
| [ai-console](/reference/examples-api/ai-console/) | example | silver | deterministic-console | portable |
| [autogen-arithmetic-agent](/reference/examples-api/autogen-arithmetic-agent/) | example | silver | scripted-arithmetic | portable |
| [biological-computer](/reference/examples-api/biological-computer/) | example | silver | headless-implementation | portable |
| [complex-tensors](/reference/examples-api/complex-tensors/) | example | silver | native-complex-tensors | portable |
| [crisis-logistics](/reference/examples-api/crisis-logistics/) | example | silver | offline-route-fixture | portable |
| [dense-linalg-solvers](/reference/examples-api/dense-linalg-solvers/) | example | silver | native-linalg | portable |
| [dentate-os-simulator](/reference/examples-api/dentate-os-simulator/) | example | silver | pinned-world-fixtures | portable |
| [finite-sets-logic](/reference/examples-api/finite-sets-logic/) | example | silver | native-finite-logic | portable |
| [finops-ledger](/reference/examples-api/finops-ledger/) | example | gold | offline-typed-reconciliation | portable |
| [graphrag](/reference/examples-api/graphrag/) | example | silver | deterministic-retrieval-parity | portable |
| [hybrid-interop](/reference/examples-api/hybrid-interop/) | example | gold | real-foreign-deterministic-model | portable |
| [langgraph-orchestrator-worker](/reference/examples-api/langgraph-orchestrator-worker/) | example | silver | scripted-orchestrator-matrix | portable |
| [lean-theorems](/reference/examples-api/lean-theorems/) | example | gold | hermetic | managed-formal |
| [magna-ev-digital-twin](/reference/examples-api/magna-ev-digital-twin/) | example | silver | circuitframe-native-numerical | portable |
| [neurosymbolic-port--belief](/reference/examples-api/neurosymbolic-port--belief/) | example | silver | native-neurosymbolic-vector | portable |
| [neurosymbolic-port--budget](/reference/examples-api/neurosymbolic-port--budget/) | example | silver | native-neurosymbolic-vector | portable |
| [neurosymbolic-port--cache](/reference/examples-api/neurosymbolic-port--cache/) | example | silver | native-neurosymbolic-vector | portable |
| [neurosymbolic-port--dedup](/reference/examples-api/neurosymbolic-port--dedup/) | example | silver | native-neurosymbolic-vector | portable |
| [neurosymbolic-port--document](/reference/examples-api/neurosymbolic-port--document/) | example | silver | native-neurosymbolic-vector | portable |
| [neurosymbolic-port--loop](/reference/examples-api/neurosymbolic-port--loop/) | example | silver | native-neurosymbolic-vector | portable |
| [neurosymbolic-port--meter](/reference/examples-api/neurosymbolic-port--meter/) | example | silver | native-neurosymbolic-vector | portable |
| [neurosymbolic-port--provenance](/reference/examples-api/neurosymbolic-port--provenance/) | example | silver | native-neurosymbolic-vector | portable |
| [neurosymbolic-port--purify](/reference/examples-api/neurosymbolic-port--purify/) | example | silver | native-neurosymbolic-vector | portable |
| [neurosymbolic-port--usage](/reference/examples-api/neurosymbolic-port--usage/) | example | silver | native-neurosymbolic-vector | portable |
| [os-simulator-world-model](/reference/examples-api/os-simulator-world-model/) | example | silver | bounded-native-world | portable |
| [polymorphism](/reference/examples-api/polymorphism/) | example | gold | native-trait-laws | portable |
| [prime-sequence](/reference/examples-api/prime-sequence/) | example | silver | native-primes | portable |
| [proof-polynomial](/reference/examples-api/proof-polynomial/) | example | silver | native-polynomial-proof | portable |
| [quarks-workflow-engine](/reference/examples-api/quarks-workflow-engine/) | example | silver | scripted-upstream-seam | portable |
| [research-agent](/reference/examples-api/research-agent/) | example | silver | deterministic-research-fixture | portable |
| [robotics-cell](/reference/examples-api/robotics-cell/) | example | gold | offline-planning-telemetry | portable |
| [scientific-domains](/reference/examples-api/scientific-domains/) | example | silver | native-scientific-domains | portable |
| [sdk-demo](/reference/examples-api/sdk-demo/) | example | silver | scripted-sdk-tools | portable |
| [sdk-multimodal](/reference/examples-api/sdk-multimodal/) | example | silver | fixture-bridge | portable |
| [semantic-library](/reference/examples-api/semantic-library/) | example | gold | consumer-fixture | portable |
| [state-space-control](/reference/examples-api/state-space-control/) | example | silver | native-control | portable |
| [trial-safety](/reference/examples-api/trial-safety/) | example | gold | synthetic-pseudonymous-fixture | portable |
| [pilot](/reference/examples-api/pilot/) | pilot | silver | bounded-adaptive-dynamics | portable |
| [benchmark--runtime-tracing--workload](/reference/examples-api/benchmark--runtime-tracing--workload/) | benchmark-correctness | silver | entry-correctness | portable |
| [benchmark--runtime-tracing--workloads--kernel](/reference/examples-api/benchmark--runtime-tracing--workloads--kernel/) | benchmark-correctness | silver | entry-correctness | portable |
| [benchmark--runtime-tracing--workloads--dap](/reference/examples-api/benchmark--runtime-tracing--workloads--dap/) | benchmark-correctness | silver | entry-correctness | portable |
| [benchmark--runtime-tracing--workloads--model-seam](/reference/examples-api/benchmark--runtime-tracing--workloads--model-seam/) | benchmark-correctness | silver | entry-correctness | portable |
| [benchmark--scientific-modular--workload](/reference/examples-api/benchmark--scientific-modular--workload/) | benchmark-correctness | bronze | entry-correctness | portable |
| [benchmark--scientific-modular--rejections--tensor](/reference/examples-api/benchmark--scientific-modular--rejections--tensor/) | benchmark-rejection | n/a | typed-rejection | portable |
| [benchmark--scientific-modular--rejections--tensor-rank2](/reference/examples-api/benchmark--scientific-modular--rejections--tensor-rank2/) | benchmark-rejection | n/a | typed-rejection | portable |
| [benchmark--scientific-modular--rejections--bridge](/reference/examples-api/benchmark--scientific-modular--rejections--bridge/) | benchmark-rejection | n/a | typed-rejection | portable |

## Canonical SDK packages

- `sema_sdk` 0.1.0: [`sdk/sema`](https://github.com/Xpitfire/sema/tree/main/sdk/sema); install with the real `sema add` command in each fresh consumer root. Installer does not supply a version/hash lock; the gate compares installed bytes.

## External and lifecycle lanes

- **quarks-upstream-oracle**: authorized access to https://github.com/flnzba/omegaXiv-v3.git exact6ec748e25c00d89a2a66ff4d6228a0cb333c32c1; separate managed CPython3.14.7 environment; pydantic2.13.0,pydantic-settings2.14.0,PyYAML6.0.3,Jinja2 3.1.6,structlog25.5.0,pydantic-ai-slim1.14.1 plus hash-locked full transitive env. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **lean-development**: real Lean4.10.0 PATH; development profile not immutable confined production acceptance. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **lean-production**: root-owned immutable Lean4.10.0 installation and digest-bound production sandbox fixture not configured. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **robotics-hardware**: real admitted vendor motion/plc/vision drivers implementations; commissioned controller/interlocks/PLC endpoint. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **crisis-live-model-routing**: trusted agency normalization endpoint; actual generator/judges/embedding/calibration identities; real routing provider absent in current namespace. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **trial-regulatory-export**: actual BoardApproval not no_signal; authorized real regulator-gateway.internal:443 endpoint. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **library-model**: genuine configured generation/embed/verifier models and calibration identities; bounded complete editing: authorized tokenizer-only preparation; actual model.load only after admission; editor output cap512 within total4096; explicit judge.bounded verifier request/response envelopes, never opaque unmetered judge fallback; genuine calibrated verification remains separate from actual software-protocol execution; unestablished calibration or builtin hash monitor embeddings are not scientific qualification. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **real-sdk**: locked managed interpreter; real-model binary and configured text/embedding/Whisper backends; authorized HF artifacts/network downloads; unverified OCR/TTS easyocr/soundfile/torchvision/sacremoses provisioned genuinely; admitted native image caption model/provider for chat_mm (separate from Python HF adapters); genuine CMU-Arctic speaker xvector dataset; never random speaker fallback; retained source/asset digests and actual model/provider identities for each selected backend. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **graphrag-serving**: Actual admitted lifecycle/model/backend installation and explicitly owned execution. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **magna-live**: Actual admitted lifecycle/model/backend installation and explicitly owned execution. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **biology-live-atomic**: authoritative managed OpenMM8.5/PDBFixer/ff14SB/TIP3P/PME/4fsHMR and verified public PDB inputs; genuine selected available OpenCL backend or explicit real CPU alternative; parent live acceptance ownership. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **biology-calibration**: Actual admitted lifecycle/model/backend installation and explicitly owned execution. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **biology-decode**: Actual admitted lifecycle/model/backend installation and explicitly owned execution. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **runtime-tracing-v3-performance**: v3 ten-lane host preflight, toolchain/power/idle conditions; paired raw source/binary/protocol-identity evidence; two complete post-repair matrices currently required. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **scientific-modular-performance**: genuine macos-arm64/linux-x86_64/windows-x86_64 archive-bound evidence. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **python-host-sdk**: locked CPython3.12.12 environment; real built sema-lang-native wheel/maturin toolchain. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **node-host-sdk**: Node22.14.0; real built NAPI addon. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
- **pilot-showcase**: locked Python env, genuine PyO3 addon already built (do not permit auto-build hidden in smoke); Rerun installed; owned subprocess lifecycle. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.
