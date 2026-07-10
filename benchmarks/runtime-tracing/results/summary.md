# Sema runtime benchmark lanes — consolidated report

- recorded: 2026-07-10T21:16:25Z
- binary: `/private/tmp/sema-target-perflanes-main/release/sema` sha256 `3f502ee2d6bdbafa…`
- sema: sema 0.1.0; rustc: rustc 1.92.0 (ded5c06cf 2025-12-08) (Homebrew); cargo: cargo 1.92.0 (Homebrew); python: 3.12.12
- build tree: `ee64bf98fe1540f7ea8a613e7142a89bb3451e4d` dirty=True
- machine: Darwin 25.1.0 arm64

## Lanes

| lane | arm A | median A (ms) | arm B | median B (ms) | overhead med | overhead p95 | RSS A/B (MB) | status |
|---|---|---|---|---|---|---|---|---|
| dap_attached | direct_run | +55.529 | dap_attached | +55.238 | -0.53% | +0.56% | 6.45/6.72 | ok |
| debug_web_serving | fresh_run_quiet | +88.603 | fresh_run_while_serving | +92.260 | +4.13% | +0.58% | 7.0/7.01 | ok |
| event_dense_audit | journal_off | +47.964 | trace | +84.846 | +76.89% | +81.04% | 6.94/7.05 | ok |
| event_dense_standard | journal_off | +47.919 | trace | +87.769 | +83.16% | +72.48% | 6.93/7.01 | GATE FAIL |
| kernel_dominant_audit | journal_off | +422.585 | trace | +428.875 | +1.49% | +6.62% | 8.36/8.41 | ok |
| model_seam_audit | journal_off | +47.825 | trace | +51.237 | +7.13% | +9.81% | 6.69/6.75 | ok |
| replay_verification | fresh_run | +37.825 | replay_verify | +72.254 | +91.02% | +65.65% | 6.43/6.91 | ok |

## Contract gates

| gate | lane | metric | max | measured | verdict |
|---|---|---|---|---|---|
| event_dense_audit_median | event_dense_audit | median_overhead_pct | 350.0 | +76.89 | PASS |
| event_dense_standard_p95 | event_dense_standard | p95_overhead_pct | 5.0 | +72.48 | FAIL |
| journal_off_vs_nojournal_binary | nojournal_binary_baseline | median_overhead_pct | 1.0 | - | NOT_MEASURABLE |
|  |  |  |  |  | no compile-time journal-elision build variant exists (sema-runtime exposes no such cargo feature); building one requires runtime changes, out of scope for this lane. Journal `off` remains a runtime toggle inside one binary. |

## Historical budgets

No pre-existing budgets: this run's overheads were recorded as the baseline in budgets.json (headroom x1.25 +1pp) and will grade subsequent runs.

**Overall: FAIL**

