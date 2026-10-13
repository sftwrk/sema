# FinOps Ledger

The explicit portable `offline-typed-reconciliation` profile discovers sorted
actual CSV files in `inbound/statements`, loads `state/ledger/current.json`, and
computes typed signed-minor-unit reconciliation decisions. Checked-in records are
synthetic example data, not customer evidence. The exact currency/amount/time/memo
rule produces unmatched, ambiguous, reconciled or escalated decisions; it does not
certify semantic matching accuracy or financial compliance.

From the repository, run `sema check examples/finops-ledger`,
`SEMA_STRICT=1 sema run examples/finops-ledger`, and
`SEMA_STRICT=1 sema assure examples/finops-ledger --grade gold` after integration.
These are acceptance instructions, not a claim of an exercised result.
`--config`, `--tenant`, `--dry-run`, `FINOPS_` environment configuration and `--set`
retain the existing typed configuration interface. `config/ledger.yaml` is
required. A configured tenant must equal the CLI tenant; mismatches fail closed.
Tenant is bound to the returned run and every batch, not claimed as database
isolation. Local discovery uses the configured inbound path rather than a constant
list. Adding/removing/renaming admitted CSV files changes actual computation.
Missing/empty/escaped roots, missing/malformed configuration and invalid statements
fail instead of succeeding with no work. Matching directories are not files.

The exact CSV header is:

```
id,account_id,currency,minor_units,posted_epoch_s,raw
```

The existing real native CSV boundary is the runtime's Rust comma-delimited
fragment, not an isolated Python process. It admits only unquoted, single-line,
exactly-six-cell rows; quoted commas/newlines reject. General RFC CSV support and
parser process isolation are not claimed. Native numeric parsing is retained;
row/account identifiers and descriptions instead preserve exact wire text after
surrounding whitespace trimming. Numeric-looking identifiers never become numbers:
accounts `001` and `1` are distinct and cannot bypass mixed-account rejection.
Every row is admitted before reconciliation. Required fields, unique line IDs,
nonempty identity/description and a single account per statement are mandatory.

`minor_units`, posting time and snapshot booking time require actual signed-64-bit
integer scalars before typed parsing. Float, fractional, boolean, string and
out-of-range representations reject; timestamps must also be nonnegative. Signed
fees stay negative. No truncation, rounding, saturation or approximate monetary
comparison is used. Supported settlement currencies are USD, EUR, GBP, CHF and JPY.
SEK, CAD and other unsupported codes reject rather than collapsing into the generic
`Currency.other` bucket. Generic `parse_currency` remains a non-settlement helper.

Snapshots are nonempty JSON lists. All required row and nested counterparty keys
must be present. Row ID/kind/currency/memo and every counterparty text field must be
actual JSON strings; wrong-base values are not coerced into accepted evidence.
Duplicate ledger IDs and unsupported currencies fail typed snapshot admission.
An accepted snapshot computes real decisions; typed snapshot rejection yields an
explicit degraded batch with zero decisions/drafts. Missing files or malformed
JSON remain hard errors rather than silently entering degraded settlement.

`main` returns `LedgerRunRecord(profile, tenant, dry_run, files, batches)` and,
unless dry-run, writes the same record to `state/last-run.json`. Each batch contains
`profile`, `tenant`, `account_id`, `statement` and `ledger_snapshot` evidence
`{uri, sha256, classification}`, actual `lines`, `decisions`, `drafts`, `degraded`
and `reason`. Evidence digests are computed from the actual source files.
Accepted batches persist at `state/batches/<statement-sha256>.json`; degraded
batches at `state/degraded/<statement-sha256>.json`. These are local last-computation
artifacts: recomputing the same statement overwrites its record, so these paths are
not a multi-tenant immutable audit store. Repeating identical admitted inputs
produces identical records and bytes. Whole-input computation finishes before the
first domain write, so a later invalid statement cannot publish earlier batches.

`--dry-run` performs the same discovery, admission and actual decision computation,
including visible degraded outcomes, but does not write batch, degraded, last-run,
regulatory or other domain artifacts. Assurance fingerprints all of `state` and
`out` before/after dry-run; CLI cases use fresh admitted roots. Runtime-owned
`.sema` journals are a separate lifecycle concern, not financial domain output.
Mutation consumers change real statement amounts and discovered file sets;
tenant consumers check matching/mismatched config and returned batch identity.

High-risk and ambiguous exact matches produce cautious, redacted analyst-only
drafts. Nothing in main exports to a regulator or invents analyst approval.
Regulated export remains a separate human-approval and real-gateway boundary.
Retained semantic candidate/recovery APIs require genuine configured providers and
calibration evidence; deterministic consumers do not establish that evidence. The
SQL helper needs its actual tenant-scoped database provider and is not this local
profile. Generated explanations cannot execute code or subprocesses.
`failed_batch_replays_fixed()` remains false until a genuine failed-batch replay
proves repair; no shadow/canary/full rollout or automatic approval is claimed.
