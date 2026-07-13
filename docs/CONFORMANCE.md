# Sema Conformance Inventory

`impl/conformance.json` is the machine-readable release ledger for documented
language constructs, operator families, and the scientific-computing profile.
It is deliberately stricter than the prose specification: documentation says
what Sema intends to mean; this inventory says which parts have repository
evidence today.

## Status contract

- `implemented` means shippable. Every lexer, parser, AST, runtime, checker,
  EBNF, tree-sitter, TextMate, LSP, test, and release-evidence cell must be
  `implemented` or explicitly `not_applicable`, and every implemented cell must
  point to a live evidence anchor. Unknown inputs must produce a typed error;
  an inert path, a generic `Undefined`, or unchecked fallback is forbidden.
- `partial` means code may execute, but at least one part of the documented
  family or its release evidence is incomplete. The row must name the gap and
  cannot set `shipping: true`.
- `planned` means the documented family has no coherent public implementation.
  It must remain unavailable or fail loudly; the row names the missing work.

Rows group only spellings that share one semantic contract. For example, the
semantic-operator row groups the calibrated `~` family, while floor division
has its own row because it has distinct exactness and error laws. The broad
math atlas is grouped by production domain (CAS, calculus, optimization,
probability, transforms, differential equations, formal solvers, and so on),
not by individual glyph. Each row's `surface` array is the reviewable spelling
inventory for that group.

The initial snapshot is intentionally conservative. A feature that has parser
and runtime code but lacks one release surface remains `partial`; a scalar
wrapper does not make a tensor/CAS family implemented. In particular, the
scientific rows preserve the open complex, quaternion, exact-number, symbolic,
linear-algebra, optimization, ODE/PDE, and Lean/SMT work instead of converting
the roadmap into false conformance claims.

## Validation

From `sema/`:

```sh
python3 scripts/validate_conformance.py
python3 scripts/test_validate_conformance.py
```

The validator fails closed on:

- malformed or unknown schema fields, coverage layers, states, and feature ids;
- catalog/row drift or duplicate ids;
- missing files, stale evidence markers, unknown anchors, and unused anchors;
- an implemented layer without evidence or a `not_applicable` cell without a
  rationale;
- a partial/planned row without a named gap;
- any shipped row with an incomplete layer, missing tests/release evidence,
  unavailable runtime, inert behavior, generic `Undefined`, or unchecked
  fallback.

The focused tests exercise the real inventory and negative fixtures for inert
or generic-undefined shipping claims, missing layers/evidence, stale anchors,
invalid JSON, and partial-row gap discipline.

## Updating the ledger

1. Add or change the implementation and tests first.
2. Add narrow evidence anchors whose marker identifies the actual feature, not
   merely the existence of a source file.
3. Update the row's layer states and exact residual gaps.
4. Promote to `implemented` only when every release cell is green and unknown
   behavior is `typed_error` (or a justified `not_applicable`).
5. Run the validator and its focused tests. Language/compiler changes still
   require the full Sema compiler, grammar, editor, and example workflow; this
   ledger does not replace those gates.

The `catalog` is explicit rather than inferred from Markdown because prose
headings do not have a stable one-to-one relationship with semantic features.
The validator guarantees internal completeness and live evidence, while review
must still add a catalog row when the normative specification introduces a new
construct, operator family, or scientific production domain.

## Advertised release profile (v0.1)

`impl/advertised-profile-v0.1.json` is the machine-readable, reviewable
proposal for the v0.1 release boundary sanctioned by
[PRODUCTION-READINESS.md](./PRODUCTION-READINESS.md): the per-row shipping bar
applies to the rows the release advertises, while every documented construct
outside the profile keeps its honest `partial`/`planned` ledger status instead
of a silent claim. The artifact never changes a ledger status; it only names,
by exact row id, which ledger rows the release advertises.

- Language rows are advertised by `impl/conformance.json` row id
  (`construct.*`, `operator.*`, `math.*`).
- Scientific rows are advertised by resolved spelling-row id
  (`<operation_id>#<spelling_index>`) and additionally pin the spelling text,
  so a moved spelling index fails closed instead of silently advertising a
  different spelling.
- Every entry records the ledger status it was advertised at plus
  `missing_evidence`: the evidence classes still blocking that row's shipping
  flip. The validator recomputes both from the live ledgers and rejects any
  drift, so a ledger change that touches an advertised row forces a
  re-reviewed profile update.
- The boundary is a proposal, not a decree: `metadata.status` is `proposed`
  with `review_required` exactly `true`; flipping it to `approved` requires
  naming at least one reviewer. Those are the only two states. An in-profile
  `planned` row is an error; out-of-profile rows must still carry an honest
  ledger status.

From `sema/`:

```sh
python3 scripts/validate_advertised_profile.py
python3 scripts/test_validate_advertised_profile.py
```

The validator fails closed on: duplicate JSON keys, unknown or missing fields,
unknown row ids or evidence classes, unsorted or duplicate entries, an
in-profile `planned` row, status/spelling/missing-evidence drift against the
ledgers, a broken ledger binding, invalid metadata, and any error from either
ledger's own fail-closed validator (both are re-validated on every run).

On success it prints a deterministic summary: in-profile counts by status for
both ledgers, `language-gaps`/`scientific-gaps` histograms (how many
in-profile rows lack each evidence class), and one `remaining-to-ship` line.
The computation is exact:

- a language row's missing classes are the coverage layers (lexer, parser,
  ast, runtime, checker, grammar, tree_sitter, textmate, lsp, tests,
  evidence) whose resolved state (coverage profile plus overrides) is neither
  `implemented` nor `not_applicable`;
- a scientific row's missing classes mirror the scientific ledger's shipping
  bar over (runtime, vm, checker, docs, lsp, tests, oracle, comparator,
  benchmark, platform): every class needs at least one evidence anchor bound
  exclusively to the row's operation; the six implementation layers must be
  `implemented`; the referenced oracle/comparator/benchmark/platform registry
  cells must be `implemented`; and the platform matrix must verify every
  required platform;
- a row is blocked while its ledger status is not `implemented` or any class
  gap remains; `remaining-to-ship` totals blocked rows and class gaps across
  both ledgers.

Driving `remaining-to-ship` to zero is necessary but not sufficient: flipping
a row to `shipping` still runs the ledgers' own shipping validation,
including exact `sema.scientific-machine-evidence/v2` artifacts for
scientific rows. `scripts/validate_advertised_profile.py --propose
--proposer <name> --date <iso-date> --out <path>` regenerates a fresh
conservative proposal (every ledger-green `implemented`/`partial` row, every
`planned` row excluded) when the boundary must be re-drawn; the regenerated
file is still a `proposed` artifact that review must accept.
