# Semantic Library

An executable local knowledge-library consumer: recursively typed JSON books and
papers enter at `read_book`/`read_paper`, then integration and source-owned
redaction produce inspectable JSON drafts. Missing files, malformed JSON, missing
nested fields, unknown enum labels and invalid citation data fail; they never
become empty or constant successful inputs. Citation years must be raw machine
integers in the existing 1400–2200 range; fractional years are rejected before
typed admission can normalize them.

## Portable consumer fixture

The default profile is explicitly `consumer-fixture` (also selectable with
`SEMA_LIBRARY_PROFILE=consumer-fixture`). Use `SEMA_DETERMINISTIC=1` for the local
monitor/age-normalizer assurance profile. This is **consumer behavior evidence
only**, not scientific claim correctness, calibrated grounding, semantic
paraphrase detection or conceptual editorial placement.

The checked-in synthetic inputs are:

- `library/books/runtime-systems.json`: two baseline chapters/claims, queue-bound
  and lease-owner, with complete nested Runtime Baseline Notes citations.
- `library/papers/new-scheduler-design.json`: fairness-round-robin and retry-budget
  claims, with complete Synthetic Scheduler Design Notes citations.
- Alternate inputs change actual nested claim content; `library/invalid` contains
  negative admission cases. `https://example.org/fixtures/...` citations identify
  synthetic consumer data, not real published evidence or invented DOIs.

From the repository root, with the current CLI:

```sh
target/debug/sema check examples/semantic-library
SEMA_LIBRARY_PROFILE=consumer-fixture SEMA_DETERMINISTIC=1 SEMA_STRICT=1 target/debug/sema run examples/semantic-library
SEMA_LIBRARY_PROFILE=consumer-fixture SEMA_DETERMINISTIC=1 SEMA_STRICT=1 target/debug/sema assure examples/semantic-library --grade gold
```

Run tree and VM profiles in separate isolated project roots when comparing
artifacts; the example writes drafts and runtime journals.

`main` returns a meaningful `LibraryPass(profile, integrated, redacted)` record.
The canonical integration preserves the two baseline chapters exactly and adds a
source-claims chapter containing both actual incoming statements and citations.
Repeated integration is structurally idempotent. Identical document titles do not
suppress novel claims; different titles do not duplicate already-present claims.
Actual claim text and ordered citation provenance, not document titles, feed the
claim projections. Embedding overlap is diagnostic, never a deduplication gate.

Artifacts:

- `out/library/runtime-systems.json`: four real fixture claim records, their
  actual chapter prose and both bibliography sources.
- `out/library/runtime-systems-redacted.json`: exactly the original typed Book
  after the canonical integrate→redact roundtrip.

The exact consumer fixture appends source-qualified lines
`<claim text> [<citation URI>#<claim id>]`. Removal ownership is the pair of
source-local claim id and citation URI. Redaction removes only those owned
records/lines and bibliography sources no longer referenced by surviving claims.
Independently sourced identical text, unrelated ids sharing a citation, unrelated
chapters, unused unrelated citations and pre-existing duplicate unrelated records
survive. An edited fixture chapter must consist entirely of its ordered
source-qualified claim lines (an optional final newline is accepted). Any
additional freeform prose, including an unqualified repeat of an owned claim
after its encoded line, is refused before writing. Surviving lines are rebuilt
only from unrelated claim records. This is deliberately not a
paraphrase-understanding model.

## Genuine semantic model profile

`SEMA_LIBRARY_PROFILE=model SEMA_DETERMINISTIC=0` selects the model-backed
user-defined `Book + Paper` and `Book - Paper` simulate operators. Supply an
actual real-model-capable CLI, admitted generation/tokenizer, embedding and
verification backends, authentic model revisions and the corresponding grounding,
overlap and coherence calibration sets. The model identity strings in
`src/models.sema` are illustrative references, **not evidence that those models or
calibrations are installed**. Missing real prerequisites block this lane; the
consumer fixture is not a silent substitute.

Templates provide the complete structured Book/Paper, actual claims, chapter
bodies and citation provenance. Model redaction asks for paper-owned attributed
mentions and paraphrases to be removed while preserving independent sources.
Positive semantic/paraphrase acceptance requires the explicitly declared actual
judges and genuine model evidence; deterministic hash-based monitor outcomes do
not qualify.

Ordinary hard structural validations run before writing either draft: incoming
claim records/citations must be present, unrelated claim records and chapter
order must survive, and source-owned records must be absent after redaction.
The shared `persist_redacted` admission boundary matches surviving chapters in
their original relative order, including affected chapters retaining unrelated
claims. It preserves wholly unaffected chapters exactly and rejects reordered
candidates before any draft write. Fully owned chapters are removed; if none
survive, one empty structural chapter retains the original first title.
The `check semantics` clauses and distribution monitors are **soft monitoring
only**. They are not hard publication guarantees or approval to publish. Gold is
the program's assurance grade, not a scientific-accuracy certification.

`LibrarySynthesis` confines reads to local inputs/drafts and writes to
`out/library/**`; document content cannot execute processes or change policy.

### Bounded complete-document model admission

Book and Paper storage remains unrestricted. Only an actual `Book + Paper` or
`Book - Paper` model edit enters resource admission. The editor reserves **512
complete-output tokens** inside its unchanged **4096 total-token budget**. The
claim verifier declares a 512-token request/16-token response envelope; the
coherence verifier declares 768/16. These are bounded editorial choices, not a
promise that every valid document or every acceptable edit will fit.

The operation plan includes generation, the task-template and context checks,
and both post-generation semantic checks. Known precheck requests are rendered
and counted exactly before admission; result-dependent requests reserve their
full declared verifier envelope. Each active budget must fit the complete plan,
including previously spent tokens and all planned model calls. Time remains the
existing cooperative deadline, checked before and after model operations; it is
not predicted inference latency.

One immutable canonical plan supplies the actual request bytes, completion cap,
tokenizer identity and budget identities used by execution. The context owns its
system/developer messages and selected task; the redundant explicit task use is
removed. Explicit templates otherwise add fully counted content—there is no
implicit text deduplication. Input JSON, flat input fields and the return schema
are all still transmitted and counted.

**First native call.** Authorized, scoped `fs.read` initialization may read the
configured tokenizer/manifest (and inspect legacy weight-file metadata) before
pure planning. It neither opens GGUF weight bytes nor loads/drops weights, runs
inference, invokes a provider, checks a template/context, or writes a draft. The
same immutable tokenizer object is reused by actual generation. Weight loading
is authorized **after successful operation admission**, with
`model.load("library/models/**")` scoped to the reviewed generation bundle
request or legacy GGUF request. Put admitted local assets under `library/models`;
existing read confinement and process/network prohibitions remain in force.
Native request counting matches inference's tokenizer postprocessor/special-token
behavior; plain text/completion counts do not include request-only special tokens.

**Bounded real verifiers.** Register an actual `@provides("judge.bounded")`
implementation taking `(prompt: str, max_tokens: int)` and returning exactly one
JSON object `{"score": number}` with a finite score in 0..1. Its request contains
the named verifier's identity/calibration, canonical tokenizer identity, complete
claim/inputs, threshold, and response contract. The runtime enforces source-bound
call quotas, request and completion ceilings, every active budget/policy, and
strict complete JSON. The arbitrary old `@provides("judge")` interface alone
still fails closed with `VerifierEnvelopeUnavailable`.

For a genuinely qualified verifier served by the **same configured local model**,
a transparent adapter may delegate exactly once:

```sema
@provides("judge.bounded")
def bounded_verifier(prompt: str, max_tokens: int) -> str !{model.invoke, model.load("library/models/**")}:
    return generate(prompt, max_tokens)
```

The delegated request, cap and returned bytes must remain unchanged. It is one
verifier call, charged once while delegate-local budget frames are still active,
not an extra hidden generation. Extra/nested model calls fail closed. Register
this adapter only in an explicitly configured real profile and source-bind it in
that profile's evidence; it is not installed as a default fixture provider.
Verifier IDs and genuine calibration evidence must match the actual backend:
calling generator weights “MiniCheck” or claiming an unestablished calibration
would not qualify this lane. The checked-in model identities remain illustrative.

`ResourceAdmissionRejected` means the known request/reserves cannot fit before
this edit's provider, generation, context/check or draft effects. Tokenizer-only
initialization is the distinct read-only boundary above. Unsupported/effectful
interpolation fails `RequestPlanningUnavailable`, never by running an estimate.
After inference, an over-cap candidate or verifier request, malformed/incomplete
JSON, nested where-clause/invariant failure, semantic failure or a real budget
breach remains a genuine failure—not an input to silently skip. Complete values
are decoded and recursively validated before repair, after each repair, and
before return; empty chapters and out-of-range nested citation years cannot be
repaired past this boundary or persisted. No input or output is truncated.

The exact native deterministic same-typed fill can be refused using its known
serialized output. That fact is never applied to a registered provider or real
model and is not an upper bound on a genuine edited Book. Hash-verifier assurance
remains explicitly deterministic evidence only. All six properties still require
64 completed admitted cases within 1024 attempts, with Gold unchanged; sparse or
unavailable domains remain incomplete.

Actual settled `complete.generate` / `complete.verifier` journal decisions bind
request/response digests, canonical counts, caps, tokenizer/backend/model identity
and verifier score/outcome without adding raw document payloads. Declared-row
`effect` records carrying `fn` are authority declarations, not performed model
loads; operation records are distinguished when checking refusal evidence.

Fixture edits and idempotent no-op branches have no model admission. The boundary
is per edit, not a transaction: `run_library` may have saved integration before
redaction refuses. Actual real-model protocol execution, source/provenance checks,
calibrated scientific acceptance and production qualification are separate gates.
