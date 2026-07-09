# FinOps Ledger

This example models a regulated payment reconciliation system. It ingests bank
files, invoices, support documents, and counterparty messages; reconciles them
against an internal ledger; flags anomalies; and drafts human-reviewed reports.

The example stresses Sema's security story:

- Model outputs are born untrusted and must be endorsed before affecting reports.
- Generated explanations cannot reach `code.exec` or `proc.spawn`.
- Regulatory exports are policy-scoped, logged, and human-gated.
- Drift monitors protect calibrated anomaly and semantic-match decisions.
- Foreign parsers are isolated because financial files are adversarial inputs.
- Regex `match` cases carve deterministic memo fields before semantic review.
- `f"..."` and `sql"..."` interpolation are validated at construction
  boundaries instead of treated as raw string concatenation.
- `args`, `config`, `container`, `component`, `provide`, and `inject` replace
  argparse-style plumbing with typed config provenance and dependency lifetimes.
- `collector` and `|>` tap candidate scores and decisions into metrics without
  changing reconciliation control flow.
- `worker`, `parallel`, and typed `=>` lambdas express bounded reconciliation
  concurrency and parallel ledger search without hand-written thread plumbing.
