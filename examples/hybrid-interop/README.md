# Hybrid Interop

This example shows Sema as an adoption layer around existing Python,
TypeScript, and C code.

The project reviews incoming documents by combining:

- Python text feature extraction kept in a normal `.py` file.
- TypeScript prompt-risk scoring kept in a normal `.ts` file.
- A C ABI distance kernel exposed through a header.
- Sema bridge declarations that add contracts, effects, policies, semantic
  descriptors, validation, diagnostics, and repair context.

The point is not to translate everything into Sema. Existing code remains in
its native ecosystem, while Sema wraps the boundary where guarantees matter.

The bridges execute the **real** foreign code. Run it (needs `python3`, `node`,
and a C compiler on `PATH`):

```bash
sema check examples/hybrid-interop
SEMA_STRICT=1 sema run examples/hybrid-interop   # strict: fails if any bridge is not real
```

The C source is compiled to a cached shared library under `.sema/native/` and
dlopen'd; the Python and TypeScript sources run in persistent worker processes.

The embedding inputs use `embed(text)` and the project's configured embedding
provider (or its deterministic reference engine). `embed` accepts no per-call
`judge` or model-selection keyword; named judges remain explicit on the
`semantics(..., judge=...)` checks where that option is actually applied.

This example also demonstrates `sem` at several levels:

- field-level meaning and deterministic refinements;
- struct-level meaning and holistic coherence checks;
- function-level meaning for stack traces and repair;
- bridge-export meaning for foreign-call blame reports.

Locale hints are deliberately modeled as non-authoritative routing metadata.
Sensitive demographic or protected-class inference must be policy-gated and
cannot be used as an ambient validator.
