# Sema runtime benchmark lanes — consolidated report

- recorded: 2026-07-12T06:33:20Z
- evidence: **POST_REPAIR_V2**
- binary: `/private/var/folders/td/pd9pjcm97n3byxf_rkbzr0vm0000gn/T/sema-runtime-snapshot.MolDev/snapshot-527647f272f837166d2742461ca46448370209508c6c0c51743ab009d3d68775/sema/bin/sema-888abffad5d14b224791ff46aa47c3e32f38cbf29f2f32f657554d4926e50cde` sha256 `888abffad5d14b22…`
- sema: sema 0.1.0; rustc: rustc 1.92.0 (ded5c06cf 2025-12-08) (Homebrew); cargo: cargo 1.92.0 (Homebrew); python: 3.12.12
- build tree: `57d0061f9e53ad9153e40bdad4048426534382b4` dirty=True
- machine: Darwin 25.1.0 arm64
- host load snapshot: 4.09/5.46/5.41 (1m/5m/15m; 16 logical CPUs)
- suite identity: machine=PASS, toolchain=PASS, source=PASS

## No-journal release-binary pair

- baseline: `/private/var/folders/td/pd9pjcm97n3byxf_rkbzr0vm0000gn/T/sema-runtime-snapshot.MolDev/snapshot-527647f272f837166d2742461ca46448370209508c6c0c51743ab009d3d68775/sema/bin/sema-888abffad5d14b224791ff46aa47c3e32f38cbf29f2f32f657554d4926e50cde` sha256 `888abffad5d14b22…`; profile `release`; features `default`
- nojournal: `/private/var/folders/td/pd9pjcm97n3byxf_rkbzr0vm0000gn/T/sema-runtime-snapshot.MolDev/snapshot-527647f272f837166d2742461ca46448370209508c6c0c51743ab009d3d68775/sema/bin/sema-4f1c41b62ee145960b93494af67cf6da8d65e53355c5fc4a7a66dbb1987d7c6e` sha256 `4f1c41b62ee14596…`; profile `release`; features `sema-runtime/no-journal`

## Required-lane manifest

- verdict: **PASS**
- missing: none
- unexpected: none
- load errors: none

## Lanes

| lane | arm A | median A (ms) | arm B | median B (ms) | overhead med | overhead p95 | RSS A/B (MB) | status |
|---|---|---|---|---|---|---|---|---|
| dap_attached | direct_run | +32.071 | dap_attached | +31.799 | -0.85% | +0.96% | 7.03/7.11 | ok |
| debug_web_serving | fresh_run_quiet | +45.970 | fresh_run_while_serving | +45.472 | -1.08% | +10.07% | 7.57/7.57 | ok |
| event_dense_audit | journal_off | +40.578 | trace | +44.790 | +10.38% | +7.63% | 7.37/7.59 | ok |
| event_dense_standard | journal_off | +40.836 | trace | +43.892 | +7.48% | +11.98% | 7.37/7.55 | GATE FAIL |
| kernel_dominant_audit | journal_off | +403.988 | trace | +403.694 | -0.08% | +1.55% | 7.78/7.93 | ok |
| kernel_standard_release | journal_off | +403.736 | trace | +404.102 | +0.11% | +1.51% | 7.79/7.93 | ok |
| model_seam_audit | journal_off | +32.987 | trace | +33.936 | +2.60% | +14.55% | 7.14/7.26 | ok |
| nojournal_binary_baseline | baseline_binary | +411.738 | nojournal_binary | +379.958 | -7.24% | -5.88% | 7.78/7.38 | ok |
| replay_verification | fresh_run | +30.872 | replay_verify | +55.034 | +78.26% | +66.70% | 7.01/7.37 | ok |

## Contract gates

- policy: **PASS**
- file sha256: `f6c7faefba942046f8ca5bab9984a159253bc06764e5e8390af8ed03d54868b7`
| gate | lane | metric | comparison | measured | threshold | evidence verdict |
|---|---|---|---|---|---|---|
| event_dense_audit_median | event_dense_audit | median_overhead_pct | <= 350.0 | +10.38 | PASS | PASS |
| event_dense_standard_p95 | event_dense_standard | p95_overhead_pct | < 5.0 | +11.98 | FAIL | FAIL |
| kernel_standard_representative_p95 | kernel_standard_release | p95_overhead_pct | < 5.0 | +1.51 | PASS | PASS |
| nojournal_vs_journal_off_binary_median | nojournal_binary_baseline | median_overhead_pct | < 1.0 | -7.24 | PASS | PASS |
| nojournal_vs_journal_off_binary_p95 | nojournal_binary_baseline | p95_overhead_pct | < 1.0 | -5.88 | PASS | PASS |

## Preserved historical budgets

- manifest: **PASS**
- schema: `sema.runtime-tracing-budgets/v2`
- file sha256: `d2ad1a2397259d1b4631d9f3243863ea659884a73a11efa728da0ff171b456e8`
| lane | metric | max | measured | verdict |
|---|---|---|---|---|
| dap_attached | median_overhead_pct | 1.0 | -0.85 | PASS |
| dap_attached | p95_overhead_pct | 1.7 | +0.96 | PASS |
| debug_web_serving | median_overhead_pct | 6.2 | -1.08 | PASS |
| debug_web_serving | p95_overhead_pct | 1.8 | +10.07 | FAIL |
| event_dense_audit | median_overhead_pct | 97.2 | +10.38 | PASS |
| event_dense_audit | p95_overhead_pct | 102.3 | +7.63 | PASS |
| event_dense_standard | median_overhead_pct | 105.0 | +7.48 | PASS |
| event_dense_standard | p95_overhead_pct | 91.7 | +11.98 | PASS |
| kernel_dominant_audit | median_overhead_pct | 2.9 | -0.08 | PASS |
| kernel_dominant_audit | p95_overhead_pct | 9.3 | +1.55 | PASS |
| model_seam_audit | median_overhead_pct | 10.0 | +2.60 | PASS |
| model_seam_audit | p95_overhead_pct | 13.3 | +14.55 | FAIL |
| replay_verification | median_overhead_pct | 114.8 | +78.26 | PASS |
| replay_verification | p95_overhead_pct | 83.1 | +66.70 | PASS |

**Overall: FAIL**

