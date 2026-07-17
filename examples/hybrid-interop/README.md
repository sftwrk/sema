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

The bridges execute real foreign code. Python and TypeScript run on every
qualified release host. C source compilation is currently qualified only on
macOS, where it requires the directly approved Command Line Tools closure:

```bash
sema check examples/hybrid-interop
SEMA_STRICT=1 sema run examples/hybrid-interop
```

On Linux, the source-backed C bridge intentionally fails before compiler
discovery. Signed, digest-pinned prebuilt libraries are supported on Unix, but
this source example does not ship a platform binary. Windows C execution also
remains disabled. The release-example gate checks the project on every host and
requires the exact typed platform rejection where execution is unqualified; it
does not silently substitute a fake kernel.

On a qualified macOS run, the C source is compiled into a private per-run
artifact, loaded, immediately unlinked, and retained only by the interpreter.
The Python and TypeScript sources run in persistent worker processes.

This example also demonstrates `sem` at several levels:

- field-level meaning and deterministic refinements;
- struct-level meaning and holistic coherence checks;
- function-level meaning for stack traces and repair;
- bridge-export meaning for foreign-call blame reports.

Locale hints are deliberately modeled as non-authoritative routing metadata.
Sensitive demographic or protected-class inference must be policy-gated and
cannot be used as an ambient validator.
