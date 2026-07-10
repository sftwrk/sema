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
