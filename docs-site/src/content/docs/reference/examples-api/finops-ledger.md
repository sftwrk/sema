---
title: "finops-ledger"
description: "Offline typed reconciliation. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 21
---

> Offline typed reconciliation. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **gold**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

Read the maintained [project README and prerequisites](https://github.com/Xpitfire/sema/blob/main/examples/finops-ledger/README.md) before running.

## Profiles and prerequisites

- **offline-typed-reconciliation**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/finops-ledger/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/finops-ledger/src/main.sema), lines 1–80 of 89. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
from finops_ledger.config import LedgerApp, LedgerRuntime, discover_statement_files
from finops_ledger.offline import OfflineBatchRecord, compute_offline_batch, persist_offline_batch
from finops_ledger.policies import LedgerOps
from std.json import encode as encode_json

assure gold

pub struct LedgerRunRecord:
    profile: str
    tenant: str
    dry_run: bool
    files: list[str]
    batches: list[OfflineBatchRecord]

pub def run_inputs(files: list[str], ledger_path: str, tenant: str, dry_run: bool) -> LedgerRunRecord !{fs.read, fs.write, ffi.call}:
    require len(files) > 0
    ordered_files = sorted(files)
    # Complete admission/computation before any domain output is written.
    batches = [compute_offline_batch(input_path, ledger_path, tenant) for input_path in ordered_files]
    record = LedgerRunRecord(profile="offline-typed-reconciliation", tenant=tenant, dry_run=dry_run, files=ordered_files, batches=batches)
    if not dry_run:
        for batch in batches:
            persist_offline_batch(batch)
        fs.write_text("state/last-run.json", encode_json(record))?
    return record

@LedgerApp
@LedgerOps
pub def main() -> LedgerRunRecord !{fs.read, fs.write, ffi.call}:
    runtime = inject LedgerRuntime
    return run_inputs(runtime.statement_files(), runtime.cfg.paths.ledger_snapshot, runtime.cfg.tenant, runtime.cfg.dry_run)

pub def domain_fingerprints(input_dir: str) -> list[str] !{fs.read}:
    mut fingerprints: list[str] = []
    if not fs.is_dir(input_dir):
        return fingerprints
    fingerprints.append(f"directory:{input_dir}")
    for name in sorted(fs.list(input_dir)):
        input_path = f"{input_dir}/{name}"
        if fs.is_dir(input_path):
            for fingerprint in domain_fingerprints(input_path):
                fingerprints.append(fingerprint)
        else:
            ensure fs.is_file(input_path)
            fingerprints.append(f"{input_path}:{file_sha256(input_path)}")
    return fingerprints

pub def output_fingerprints() -> list[str] !{fs.read}:
    # Audit every write prefix admitted by LedgerOps, not unrelated exports.
    return domain_fingerprints("state") + domain_fingerprints("out/metrics")

test "dry run computes actual discovered decisions without domain writes":
    before = output_fingerprints()
    record = run_inputs(discover_statement_files("inbound/statements"), "state/ledger/current.json", "dry-tenant", true)
    ensure record.dry_run and record.tenant == "dry-tenant"
    ensure record.files == ["inbound/statements/01-primary.csv", "inbound/statements/02-review.csv"]
    ensure len(record.batches) == 2
    ensure record.batches[0].decisions[0].ledger_entry_id == Some("entry-primary")
    ensure len(record.batches[1].drafts) == 1
    ensure all(batch.tenant == "dry-tenant" for batch in record.batches)
    ensure output_fingerprints() == before

test "degraded dry run also writes no domain records":
    before = output_fingerprints()
    record = run_inputs(["inbound/statements/01-primary.csv"], "state/invalid-ledger.json", "dry-tenant", true)
    ensure record.batches[0].degraded
    ensure len(record.batches[0].decisions) == 0
    ensure output_fingerprints() == before

test "all statements admit before any batch publication":
    before = output_fingerprints()
    mut rejected = false
    expect admitted_run = run_inputs(["inbound/statements/01-primary.csv", "inbound/zz-mixed-accounts.csv"], "state/ledger/current.json", "no-write", false):
        pass
    except Error:
        rejected = true
    ensure rejected
    ensure output_fingerprints() == before

test "tenant binds actual discovered alternate-file computation":
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/finops-ledger) contains 14 admitted source files and 39 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `assurance`
- `config`
- `domain`
- `ingest`
- `main`
- `metrics`
- `models`
- `native-agent`
- `native-binary`
- `native-clock`
- `native-code`
- `native-config`
- `native-crypto`
- `native-csv`
- `native-db`
- `native-env`
- `native-event`
- `native-fs`
- `native-http`
- `native-io`
- `native-json`
- `native-log`
- `native-mcp`
- `native-memory`
- `native-net`
- `native-observe`
- `native-package`
- `native-path`
- `native-physics`
- `native-proc`
- `native-protocol`
- `native-receiver-bytes`
- `native-receiver-code`
- `native-receiver-dict`
- `native-receiver-list`
- `native-receiver-model`
- `native-receiver-physics-field`
- `native-receiver-physics-group`
- `native-receiver-physics-network`
- `native-receiver-physics-particles`
- `native-receiver-quantity`
- `native-receiver-signal`
- `native-receiver-str`
- `native-receiver-structtype`
- `native-receiver-task`
- `native-receiver-tensor`
- `native-semantic`
- `native-simulation`
- `native-skills`
- `native-sql`
- `native-stream`
- `native-toml`
- `native-tools`
- `native-truth`
- `native-ui`
- `native-yaml`
- `offline`
- `policies`
- `reconcile`
- `reporting`
- `storage`
- `supervision`
- `totals`
