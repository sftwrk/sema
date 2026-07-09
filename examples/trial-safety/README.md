# Trial Safety

This example models clinical-trial adverse-event intake and safety review. It is
not a medical-decision engine. It structures evidence, deduplicates reports,
routes cases, drafts review packets, and records human adjudication.

The example stresses high-stakes honesty:

- PHI is policy-scoped and redacted before export.
- `simulate` extracts candidates but cannot diagnose or recommend treatment.
- Statistical claims require calibrated judges and active monitors.
- Human safety-board approval is the only path to final adjudication.
- Interop uses isolated parsers for documents submitted by trial sites.
