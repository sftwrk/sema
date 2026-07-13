# Sema runtime performance policy v3 — qualification report

- policy: `sha256:d60c66a32a9f9a57228bd456c7a274b7e3705fc053ae1fdd0649c1f13707f0dc` (active)
- v3 verdict: **FAIL**
- noise control: **FAIL**
- host preflight: **INVALID**

## Binding v3 rules

| rule | lane | metric | measured | limit | verdict |
|---|---|---|---:|---:|---|
| noise-p95-absolute-delta | noise_control | p95_absolute_delta_ms | - | ≤ 2.0 ms | NOT_COMPARABLE |
| noise-baseline-drift | noise_control | baseline_first_vs_last_drift_pct | - | ≤ 2.0 percent | NOT_COMPARABLE |
| kernel-standard-median | kernel_standard_release | median_overhead_pct | - | ≤ 2.0 percent | NOT_COMPARABLE |
| kernel-standard-p95 | kernel_standard_release | p95_overhead_pct | - | < 5.0 percent | NOT_COMPARABLE |
| dense-standard-wall | event_dense_standard | median_wall_delta_ns_per_observation | - | ≤ 500 ns/observation | NOT_COMPARABLE |
| dense-standard-cpu-median | event_dense_standard | median_cpu_delta_ns_per_public_effect_record | - | ≤ 500 ns/public-effect-record | NOT_COMPARABLE |
| dense-standard-cpu-p95 | event_dense_standard | p95_cpu_delta_ns_per_public_effect_record | - | ≤ 600 ns/public-effect-record | NOT_COMPARABLE |
| dense-audit-median | event_dense_audit | median_overhead_pct | - | ≤ 350.0 percent | NOT_COMPARABLE |
| dap-median-delta | dap_attached | median_signed_delta_ms | - | ≤ 2.0 ms | NOT_COMPARABLE |
| dap-p95-delta | dap_attached | p95_signed_delta_ms | - | ≤ 5.0 ms | NOT_COMPARABLE |
| debug-web-median-delta | debug_web_serving | median_signed_delta_ms | - | ≤ 2.0 ms | NOT_COMPARABLE |
| debug-web-p95-delta | debug_web_serving | p95_signed_delta_ms | - | ≤ 7.5 ms | NOT_COMPARABLE |
| debug-health-p95 | debug_web_serving | http_read_classes.health.p95_ms | - | ≤ 2.0 ms | NOT_COMPARABLE |
| debug-manifest-p95 | debug_web_serving | http_read_classes.manifest.p95_ms | - | ≤ 5.0 ms | NOT_COMPARABLE |
| debug-sources-p95 | debug_web_serving | http_read_classes.sources.p95_ms | - | ≤ 5.0 ms | NOT_COMPARABLE |
| debug-cold-first-page-p95 | debug_web_serving | http_read_classes.cold_first_page.p95_ms | - | ≤ 25.0 ms | NOT_COMPARABLE |
| debug-warm-event-pages-p95 | debug_web_serving | http_read_classes.warm_event_pages.p95_ms | - | ≤ 10.0 ms | NOT_COMPARABLE |
| model-seam-median-delta | model_seam_audit | median_signed_delta_ms | - | ≤ 2.0 ms | NOT_COMPARABLE |
| model-seam-p95-delta | model_seam_audit | p95_signed_delta_ms | - | ≤ 6.0 ms | NOT_COMPARABLE |
| replay-median-delta | replay_verification | median_signed_delta_ms | - | ≤ 28.0 ms | NOT_COMPARABLE |
| replay-p95-delta | replay_verification | p95_signed_delta_ms | - | ≤ 35.0 ms | NOT_COMPARABLE |
| kernel-audit-median | kernel_dominant_audit | median_overhead_pct | - | ≤ 2.9 percent | NOT_COMPARABLE |
| kernel-audit-p95 | kernel_dominant_audit | p95_overhead_pct | - | ≤ 9.3 percent | NOT_COMPARABLE |
| nojournal-median | nojournal_binary_baseline | median_overhead_pct | - | < 1.0 percent | NOT_COMPARABLE |
| nojournal-p95 | nojournal_binary_baseline | p95_overhead_pct | - | < 1.0 percent | NOT_COMPARABLE |

## Immutable v2 migration appendix

**NOT REGRADED; NONBLOCKING HISTORICAL EVIDENCE.**

- file sha256: `5dcfcb99bf287410694f121ca87b03edb55fa0bc74bb47fec07ba475ed25897a`
- v2 reported verdict: **FAIL**
- treatment: `IMMUTABLE_NOT_REGRADED_NONBLOCKING_APPENDIX`

## Evidence issues

- cross-lane records must be non-empty JSON objects
- noise-control lane is missing
