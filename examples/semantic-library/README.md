# Semantic Library

This example focuses on user-defined semantic operators and field-level semantic
contracts. It models a knowledge-library workflow where a `Paper` can be
integrated into a `Book` with `+`, or removed/redacted from a `Book` with `-`.

The point is not text concatenation. Operators are typed, policy-scoped
interfaces with model-backed behavior and postconditions:

- `Book + Paper` returns a book whose chapters incorporate the paper's claims in
  the correct conceptual locations.
- `Book - Paper` returns a book where the paper's substantive claims are absent
  while unrelated material remains coherent.
- Inline field `sem` descriptors and refinements feed validation, constrained
  decoding, diagnostics, and repair context.
- Native templates assemble role-scoped model context for integration/redaction
  tasks, and `LibraryEditorContext` models context as a small state machine.
