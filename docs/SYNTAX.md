# Sema Syntax Reference

> Status: authoring reference for the design corpus. `LANGUAGE.md` remains the
> semantic authority; this file makes the surface syntax concrete enough for
> example review and project-mode `sema check` / strict-run fixtures.

Examples are classified at each fence: **complete executable project**, **named-real-context fragment** (compose only with its named project, never invent missing helpers), **exact rejection** (with the expected admission diagnostic), or **non-runnable signature/sketch/foreign code**. A `text` fence is not a Sema program. Model examples explicitly distinguish configured real backends from opt-in deterministic mock tests; neither a declaration nor a successful parse proves execution, model quality, calibration, or an assurance grade.

## 1. File Shape

Sema uses Python-style indentation and soft keywords. A file is a module; a file may
contain imports, models, structs, enums, traits, policies, functions, operators, events,
subscribers, monitors, protocols, and supervision scopes.

**Non-runnable signature/sketch.** Module layout only: package paths, abbreviated hash and ellipsis are placeholders, not an executable project. See the complete configuration project in §14.

```text
from package.module import Name
import package.other as other

assure silver

model writer = model("qwen3-4b-instruct", rev="sha256:...", role=generator)

pub struct Item:
    sem "A semantic value"
    name: str sem "Human-readable item name"

def main() -> None:
    ...
```

Modules, imports, and `pub` visibility are canonical per LANGUAGE.md §5.18: one file =
one module, packages root at `sema.toml`, declarations are module-private unless `pub`,
no wildcard imports, explicit re-export. The module is the attachment unit for `assure`
grades, module-level policies, and monitor budgets; grade precedence is manifest default
< module `assure` < per-function `@assure`.

## 2. Semantic Descriptors

`sem` may appear on structs, fields, functions, operators, bridge exports, and
long out-of-line declarations. These descriptors become part of canonical
flattening, diagnostics, generated schemas, constrained decoding, contract
blame, policy decisions, stack traces, and self-repair context.

**Non-runnable signature/sketch.** Schema declaration with a semantic judge obligation, not a program with inputs and a configured judge.

```text
struct CustomerInput:
    sem "Customer intake record received from a public boundary"
    name: str sem "Customer display name, not a legal identity proof"
    age: int sem "Customer age in whole years" where 0 <= value <= 130
    check semantics("fields describe one internally coherent customer intake",
                    self, alpha=0.02)
```

Field syntax:

**Non-runnable signature/sketch.** Field-production signature. Type, predicate and normalizer are grammar roles, not concrete values.

```text
name: Type sem "meaning" where predicate coerce by normalizer
```

- `sem "meaning"` is optional but recommended for public boundary types.
- `where predicate` is a deterministic field refinement over `value`.
- `coerce by normalizer` names a boundary normalizer used before validation.
- Existing `sem Type.field = "..."` declarations remain valid for long or
  cross-cutting descriptors.
- A struct-level `sem` describes the whole value and runs before field
  descriptors in canonical flattening.
- Function, operator, and bridge-export `sem` descriptors describe call intent
  and are attached to boundary failures.

Example accepting a textual age at a boundary:

**Non-runnable signature/sketch.** Boundary normalization signature. normalizer must be an explicit configured model; no model binding or input fixture is supplied here.

```text
struct IntakeProfile:
    age: int sem "Human age; accepts numerals or spelled-out English" where 0 <= value <= 130 coerce by parse_age

simulate def parse_age(raw: str) -> int by normalizer:
    sem "Extract the age expressed by raw text as a whole number of years"
    budget tokens=32, time=1s
    ensure 0 <= result <= 130
    check semantics("result is the age expressed by raw", raw, result, alpha=0.01)
```

(A model-backed normalizer is a `simulate def`; a plain `def` with a contract-only body
would be the degenerate-body defect LANGUAGE.md §5.7 lints against.)

Boundary behavior:

- Function parameters and return values are contract boundaries.
- Field `where` predicates run before a value can enter checked code.
- Struct-level `check semantics(...)` clauses run after deterministic field
  validation and can make the boundary amber or failed.
- Failed fields produce `ContractViolation` with field path, semantic
  descriptor, enclosing struct/function descriptors, raw value, normalized
  value if any, blame party, and stack trace.
- A supervised scope may retry a normalizer or invoke a repair path, but the
  failed value cannot flow onward unhandled.
- Sensitive demographic/protected-class inference is policy-gated. It must not
  be an ambient class-level validator for adverse decisions.

## 3. Contracts

Contracts are part of public signatures and the verification cache key.

**Non-runnable signature/sketch.** Contract-only signature; not a function implementation. A real normalize body must compute and return normalized scores.

```text
def normalize(scores: list[f32]) -> list[f32]:
    require len(scores) > 0
    ensure all(0.0 <= s <= 1.0 for s in result)
    check semantics("result preserves ranking order", scores, result, alpha=0.01)
```

`require`, `ensure`, and `invariant` are blocking. `check` carries graded
evidence and can make a verification result amber rather than green.

Statement-position clauses are the assertion vocabulary — including the
semantic assert (LANGUAGE.md §5.4/D35). There is no `assert` keyword: the
token is reserved and a statement-position `assert` is a parse error whose
fix-it names `ensure` (hard) and `check` (soft).

**Non-runnable signature/sketch.** Mid-body contract shape. Route, draft_route and a calibrated judge are application context.

```text
def triage(note: str) -> Route !{model.invoke}:
    plan = draft_route(note)
    ensure plan.eta_minutes <= 30                       # sound mid-body assertion
    ensure semantics("route stays inside the service area", plan, alpha=0.02)
                                                        # hard semantic assertion: calibrated
                                                        # judge required; region statistical(α)
    check  semantics("rationale cites the note's symptoms", plan)
                                                        # soft: graded evidence, never blocks
    return plan
```

### 3a. Effect rows (`!{...}`)

The `!{...}` row after a signature is the capability budget — the effects a
function may perform, and what its callers inherit (§3.6). Reading rules:

- `!{}` — a positive, checkable claim of **purity**: no model calls, no I/O.
- `!{fs.read, model.invoke}` — exactly these capabilities.
- `!{*}` — the explicit **all-effects wildcard** (top). A loud, `bronze`-only
  escape hatch: `sema check` warns on it at `bronze` and rejects it at
  `silver`+, and the runtime denies a `!{*}` function under any restricting
  policy. It is not the useful star — effect-polymorphic higher-order code uses
  a reserved row variable `!e`, not grant-all.
- *row omitted* — **inferred**, fail-closed (never a wildcard). `sema check`
  derives the row from the call graph and checks the body against it, so at
  `assure silver`+ the annotation is required only where the omission hides
  something: the inferred row is **non-empty**, the callable is on the module's
  **public surface**, or inference could **not determine** the row (dynamic
  dispatch, a call through a function value, an `equation` or foreign callee).
  A module-private callable proved pure needs no annotation. `simulate`/`by`,
  `ported def ... from`, and `provide` derive their row elsewhere and are exempt.

**Non-runnable signature/sketch.** Effect-row signatures. AdverseEvent/Seriousness and the real sema_lang_sdk.stt Python module are application dependencies; Python dispatch needs ffi.call, not proc.run.

```text
import python

pub def is_serious(e: AdverseEvent) -> bool !{}:        # exported: the row is contract
    return e.seriousness == Seriousness.death

def transcribe(p: str) -> str !{ffi.call, fs.read}:    # exactly these caps
    return python.call("sema_lang_sdk.stt", "transcribe", [p])
```

## 4. Semantic Operators

Sema supports operator definitions as typed declarations. They are the native
successor to library-level overloaded operators on a wrapper value, but with compiler-visible
effects, contracts, policy, monitors, and honest graded postconditions.

Deterministic overload:

**Non-runnable signature/sketch.** Money operator signature; the application must declare Money and its currency representation.

```text
operator +(left: Money, right: Money) -> Money:
    require left.currency == right.currency
    return Money(currency=left.currency, minor_units=left.minor_units + right.minor_units)
```

Semantic overload:

**Non-runnable signature/sketch.** Model-backed operator signature. Book/Paper/editor are explicit application dependencies, not implicit builtins.

```text
simulate operator +(book: Book, paper: Paper) -> Book !{model.invoke, model.embed} by editor:
    sem "Integrate the paper into the book at the correct conceptual locations"
    budget tokens=4096, time=12s
    ensure result.title == book.title
    check semantics("all claims from paper are present in result with coherent context", paper, result, alpha=0.01)
    check semantics("result preserves the book's unrelated content", book, paper, result, alpha=0.01)
```

Removal is the same mechanism:

**Non-runnable signature/sketch.** Model-backed removal signature with the same Book/Paper/editor dependencies as addition.

```text
simulate operator -(book: Book, paper: Paper) -> Book !{model.invoke, model.embed} by editor:
    sem "Remove or redact the paper's claims from the book while preserving unrelated material"
    budget tokens=4096, time=12s
    check semantics("no substantive claim from paper remains in result", paper, result, alpha=0.01)
    check semantics("unrelated book content remains coherent", book, paper, result, alpha=0.01)
```

Dispatch rules:

- Built-in scalar operations win for built-in scalar operands.
- User operators apply only when their operand types match.
- Ambiguous overloads are compile errors.
- Operators are not stringly hooks; they are functions with effect rows,
  contracts, policy reachability, journal events, and verification artifacts.
- A semantic operator returning a generated value labels it `untrusted` until
  its blocking contracts pass; semantic `check` clauses add evidence and can
  require monitor coverage.

Operators overload the existing precedence classes only (`+`, `-`, `*`, `/`, `%`,
`&`, `|`, `^`, `<<`, `>>`). Custom infix tokens (`operator infix "⊖" precedence …`)
are rejected: nothing could invoke them.

## 5. Models

Models are pinned values. No model reference may float to provider defaults.

**Non-runnable signature/sketch.** Pinned-model signature. The abbreviated digest and calibration label are illustrative and cannot be used as real model identity.

```text
model judge = model(
    "minicheck-770m",
    rev="sha256:...",
    role=verifier,
    calibration="calsets/domain@v1",
)
```

Changing a judge or calibration changes program semantics.

## 6. Policy

Policies grant typed capabilities and deny dangerous effects by construction.

**Non-runnable signature/sketch.** Policy signature. generated_text/document/summarize are representative application call claims, not executable business operations in this block.

```text
policy NoExec:
    allow:
        model.invoke, model.embed
    forbid cap:
        code.exec, proc.spawn, policy.change
    examples:
        deny:
            code.exec(generated_text)
        allow:
            summarize(document)
    justification "Generated content must never become execution authority."
```

Policies meet across nested scopes. A callee cannot widen authority inherited
from its caller. The compact block form is sugar for repeated one-line rules,
and the formatter may expand or collapse it without changing semantics.

- Vocabulary: `allow`, `forbid`, `examples:` (`allow:`/`deny:` groups),
  `justification "…"` (quoted in every denial). A `deny` rule (write `forbid`),
  `where` predicates, `budget` rows, and unknown words are check/load errors.
- Attachment: `sema.toml [policy] root = "P"` (program), `policy attach P`
  (calls of callables defined in that module plus its top-level statements),
  `@P` (declaration), `with policy(P):` (block). Module and decorator policies
  are pushed before parameter binding, so defaults and `@inject`ed values run
  under them.

## 7. Bridge Declarations

`bridge` declares a typed membrane over existing foreign code. Normal native
files stay normal native files; Sema names only the exposed contract surface.

**Non-runnable foreign/signature sketch.** Foreign-bridge declarations with abbreviated digest and external files/types. The actual library and full checksum are required for loading; this is not a complete interop project.

```text
bridge python.inline text_features from "foreign/python/text_features.py":
    expose:
        def extract_text_features(doc: DocumentInput) -> TextFeatures !{ffi.call}:
            sem "Call trusted Python text-feature code and revalidate the result"
            require len(doc.body) > 0
            ensure result.token_count >= 1
            check semantics("features are supported by the document text",
                            doc, result, alpha=0.02)

bridge js.component web_risk from "foreign/ts/web_risk.ts":
    expose def classify_prompt_risk(doc: DocumentInput) -> WebRisk !{ffi.call}:
        sem "Run TypeScript risk scoring inside the governed component tier"
        ensure 0.0 <= result.score <= 1.0

bridge c.abi simd_distance from "foreign/c/simd_distance.h":
    link "vendor/libsimd_distance.a" sha256="sha256:..."
    expose def cosine_distance(a: Embedding, b: Embedding) -> f32 !{ffi.call}:
        sem "Call a C ABI distance kernel over validated embeddings"
        ensure 0.0 <= result <= 2.0
```

Inline blocks are allowed for small adapter glue:

**Complete executable project — `syntax-python-title-bridge`.** Save the Sema block as `src/main.sema` in a project with `sema.toml`; an empty manifest is sufficient. Prerequisites: the supported CPython worker; begin python/end python is foreign Python inside a Sema bridge, never an independent Sema fence. Its assertions are acceptance criteria, not a claim of a run in this document.

```sema
bridge python.isolated title_glue:
    expose def normalize_title(raw: str) -> str !{ffi.call}:
        sem "Normalize display whitespace in an isolated Python worker"
        ensure len(result) > 0
    begin python
        def normalize_title(raw):
            return " ".join(raw.split())
    end python

def main() -> str !{ffi.call}:
    title = title_glue.normalize_title("  Sema   reference  ")
    ensure title == "Sema reference"
    return title
```

Bridge rules:

- Use existing `.py`, `.ts`, `.c`, `.h`, or package files by default.
- Use `expose:` to list multiple exposed Sema signatures inside one bridge
  without repeating `expose def`.
- Optional hybrid double-extension files such as `adapter.sema.py` are allowed
  for mostly-native files with a small Sema bridge header.
- Single new extensions such as `.semapy` are deferred; they lose host-language
  editor/toolchain behavior.
- `python.inline` and `js.host` are trusted fast paths with weakened
  confinement. Generated or policy-critical code uses `python.isolated`,
  `js.component`, or an out-of-process host.
- Foreign return values are re-validated at the membrane and are `untrusted`
  until blocking contracts pass.

## 8. `simulate`

`simulate def` and `simulate operator` bind a typed interface to a model-backed
implementation. The body declares semantics, examples, budgets, and contracts.

**Named-real-context fragment — `syntax-summarize`.** Compose with the Article/Summary/Sentiment declarations, writer model, and main in [LANGUAGE §5.5](./LANGUAGE.md#55-sem-descriptors-and-simulate--generative-interfaces). Use that example’s explicit mock manifest only for shape tests; real generation/judging needs configured providers.

```sema
simulate def summarize(article: Article) -> Summary by writer:
    sem "Summarize for a professional dashboard"
    budget tokens=512, time=2s
    ensure len(result.topics) >= 1
    check semantics("headline is supported by article body", article, result, alpha=0.01)
```

The implementation is not a prompt string. The compiler extracts a meaning IR
from names, types, descriptors, examples, and contracts.

## 9. Monitors

Monitors watch distribution assumptions behind statistical claims.

**Non-runnable signature/sketch.** Monitor attachment signature for summarize in §8; runtime calibration and observation evidence are separate prerequisites.

```text
monitor summary_drift on summarize:
    capture result.embedding, result.topics
    test conformal_martingale(alpha=0.01)
    on drifted: alert("summary distribution drifted")
    on undecided: log.debug("insufficient evidence")
```

- Vocabulary: `on <function>` (required), `capture`, `test conformal_martingale(alpha=…)`
  (alpha a float literal in (0, 0.5], default 0.01), `on drifted:`, `on undecided:`.
  `baseline`, other tests or verdicts, and a struct-returning target without
  `capture` are check errors.
- `capture a, b, len(xs)` evaluates per observation with `result` bound; a bare
  struct-field name abbreviates `result.<name>`, and raises `MonitorError` if the
  name is also bound at the call. One martingale per channel at alpha/k.

Monitors compute statistics and yield three-valued verdicts; they are not the event
system. Typed domain signals with per-delivery handlers are `event`/`subscriber`
(§17 below; LANGUAGE.md §5.19), and a monitor may attach to an event stream
(`monitor X on SomeEvent:`) as a capture source.

## 10. Supervision And Healing

Healing is structural and patch-scoped.

**Non-runnable signature/sketch.** Supervision signature. last_good_snapshot, gates_hold and ingest must be real application functions; no passing safety gate is invented here. The complete LANGUAGE §5.11 example instead exercises explicit rejection and fallback.

```text
def run_pipeline() -> str !{model.invoke, code.patch, observe.record}:
    supervise pipeline:
        restart limit=2, window=60s
        fallback last_good_snapshot()
        heal attempts=1, window=6h:
            require gates_hold()
            rollout shadow -> canary -> full
        return ingest()
    return "recovered"
```

The healer has `code.patch` only for the blamed region and no endorsement power.
`restart`/`fallback`/`heal` are direct lines of `supervise:` only; `restart` takes
`limit=`/`window=`, `heal` takes `attempts=`/`window=` (no `scope=`, no `budget=`),
and a `heal:` block holds only `require` and `rollout` lines. Kwargs on the
`supervise` line itself and top-level `supervise Name:` suites are rejected.

## 11. Interop

Use `native import` for mature ecosystem bindings and `ported def` for
toolchain-deterministic translation of self-contained algorithmic code.

**Non-runnable signature/sketch.** Interop declaration shape. python.isolated.pdf and vendor/lev.py must exist in the host project; this excerpt does not install them.

```text
native import python.isolated.pdf as pdf

ported def levenshtein(a: str, b: str) -> int from "vendor/lev.py":
    ensure result >= 0
```

Generated or untrusted foreign code must use isolated worker or component tiers.

## 12. Interpolation, Match, Regex, And SQL

Interpolated literals are typed templates with provenance, not plain string
concatenation.

**Non-runnable signature/sketch.** Validated string expression shape. case_id/summary and the semantic judge belong to the calling application.

```text
message = validate f"Case {case_id}: {summary}":
    sem "Analyst-facing case notice"
    ensure len(value) <= 240
    check semantics("message contains no raw account numbers or secrets",
                    value, alpha=0.01)
```

Rules:

- `f"..."` returns `str` and preserves segment provenance.
- The result trust label is the meet of literal text and all interpolated
  values.
- `validate <expr>:` creates a local contract boundary where `value` names the
  constructed candidate.
- `{{` and `}}` escape braces.

`match` supports structural cases, exact literals, regex cases, captures, and
guards:

**Non-runnable signature/sketch.** Pattern-match fragment shape, not standalone source. PaymentMemo/FeeMemo/ChargebackMemo/UnknownMemo and parse_money are domain declarations; returns require an enclosing function.

```text
match memo:
    case re"^ACH CREDIT (?P<counterparty>[A-Z0-9 .-]+) REF (?P<ref>[A-Z0-9-]+)$":
        return PaymentMemo(counterparty=counterparty, reference=ref)
    case re"^FEE (?P<minor_units:int>[0-9]+) (?P<currency>[A-Z]{3})$":
        return FeeMemo(amount=parse_money(currency, minor_units))
    case text if semantics("memo describes a chargeback", text, alpha=0.02):
        return ChargebackMemo(raw=text)
    case _:
        return UnknownMemo(raw=memo)
```

Regex rules:

- `re"..."` compiles at build time.
- Named captures become local bindings in the case body.
- `(?P<name:Type>...)` applies a deterministic parser; parse failure means the
  case does not match.
- Regex/string matches need a wildcard case for `assure silver` and above.
- Semantic guards type the branch as `statistical(alpha)` and require monitor
  coverage.

SQL interpolation returns `SqlQuery`, not `str`.

**Non-runnable signature/sketch.** SQL template shape. tenant/counterparty/time inputs and sql helpers are host application dependencies.

```text
query = validate sql"""
    select id, amount_minor, currency, memo
    from ledger_entries
    where tenant_id = {tenant_id}
      and counterparty_id = {counterparty_id}
      and booked_epoch_s >= {start_epoch_s}
""":
    sem "Read-only tenant-scoped ledger lookup"
    ensure sql.read_only(value)
    ensure sql.has_parameter(value, "tenant_id")
    check semantics("query cannot read outside the requested tenant",
                    value, alpha=0.01)
```

SQL rules:

- Interpolation holes are bound parameters by default.
- Dynamic identifiers require `sql.ident(trusted_name)`.
- Dynamic fragments require `sql.fragment(validated_fragment)`.
- Executing a query adds `db.read`, `db.write`, or `db.schema`.
- A raw `str` cannot be executed as SQL.
- Rendering SQL to text is audit-only and redacts parameter values.

## 13. Native Templates And Contexts

`template` declares a typed prompt builder. It returns `Prompt[T]`, not `str`,
and preserves roles, slots, placeholders, token estimates, trust labels, and
source spans.

**Non-runnable signature/sketch.** Prompt signatures. Book/Paper/Audience and claim data are application context, not prelude types.

```text
template editor_system() -> Prompt[Book]:
    sem "Stable context for a careful book editor"
    role system:
        text "You are a precise editor. Preserve facts and citations."
    role developer:
        text "Do not invent claims. Keep unrelated material intact."
    ensure prompt.tokens <= 1024

template integrate_task(book: Book, paper: Paper) -> Prompt[Book]:
    sem "Task context for integrating a paper into a book"
    role user:
        text f"Book: {book.title}"
        text f"Paper: {paper.title}"
        for claim in paper.claims:
            text f"- claim: {claim.text}"
        match paper.audience:
            case Audience.scientific:
                text "Preserve technical caveats and citations."
            case _:
                text "Use clear prose without losing precision."
    ensure prompt.tokens <= 4096
    check semantics("prompt requests integration, not blind append",
                    prompt, alpha=0.01)
```

Template rules:

- Template bodies use ordinary Sema control flow: `if`, `for`, `match`,
  `validate`, and function calls.
- `text` emits a prompt fragment. It may use `f"..."` or literal strings.
  `role` and `text` are legal only in a `template` body.
- Placeholders type-check before rendering.
- Untrusted values cannot flow into `system` or `developer` roles unless they
  pass validation or an explicit policy grant.
- Rendering is deterministic unless the template body calls effectful code.

`context` declares a state machine over prompt slots:

**Non-runnable signature/sketch.** Context transition signatures composed with application editor_system/integrate_task/redact_task templates. Missing templates are not inferred.

```text
context LibraryEditorContext:
    state idle | integrating | redacting
    slot base = editor_system()
    transition idle -> integrating on integrate(book: Book, paper: Paper):
        replace slot task = integrate_task(book, paper)
        ensure tokens(self) <= 8192
    transition integrating -> redacting on redact(book: Book, paper: Paper):
        replace slot task = redact_task(book, paper)
```

Context rules:

- A slot's roles come from its template value; `role <r>` on a `slot` or
  `replace slot` line is rejected (it was never read).
- The context starts in its first declared `state`; transitions are checked
  against declared states.
- A transition body holds only `replace slot …`, `ensure`, and `check` lines.
- A context has no `model` line: the model is the `by` binding of the
  `simulate def` that uses it.
- Retained context uses `memory.retain`; retrieval uses `memory.query`.
- Model calls consume prompt values through `use template ...`. The reference
  `use context C.event(args)` creates a fresh initial-state context and rejects
  a wrong source state before slot/transition effects; persistent instances are not implemented.

## 14. Native Config And Injection

`args` declares the command-line surface as typed data:

**Named-real-context fragment — `syntax-model-config`.** Concatenate the three Sema blocks in §14, in order, as `src/main.sema`; use an empty `sema.toml`. The final main asserts injected identity and configuration. No model backend is needed because the example never invokes it.

```sema
args LedgerCli:
    tenant: str = option("--tenant", default="demo")
    dry_run: bool = flag("--dry-run")
```

`config` merges declared sources into a typed tree. Every value keeps its source
provenance and must pass contracts before startup continues.

**Named-real-context fragment — `syntax-model-config`.** Concatenate the three Sema blocks in §14, in order, as `src/main.sema`; use an empty `sema.toml`. The final main asserts injected identity and configuration. No model backend is needed because the example never invokes it.

```sema
config LedgerConfig:
    tenant: str = LedgerCli.tenant
    paths:
        inbound_dir: str = "inbound/statements"
        ledger_snapshot: str = "state/ledger/current.json"
    model:
        temperature: float = 0.1 where 0.0 <= value <= 2.0
        max_tokens: int = 4096 where value > 0
```

`container`, `component`, `provide`, and `inject` declare the dependency graph:

**Named-real-context fragment — `syntax-model-config`.** Concatenate the three Sema blocks in §14, in order, as `src/main.sema`; use an empty `sema.toml`. The final main asserts injected identity and configuration. No model backend is needed because the example never invokes it.

```sema
model anomaly_base = model("anomaly-writer")

provide anomaly_writer(cfg: LedgerConfig) -> Model lifetime singleton:
    return anomaly_base.with(cfg.model)

component LedgerRuntime:
    lifetime singleton
    inject:
        cfg: LedgerConfig
        writer: Model named "anomaly_writer"
    def statement_dir() -> str !{}:
        return self.cfg.paths.inbound_dir

container LedgerApp:
    args LedgerCli
    config LedgerConfig
    bind Model named "anomaly_writer" = anomaly_writer(LedgerConfig)
    bind LedgerRuntime

@LedgerApp
def main() -> dict[str, any] !{}:
    runtime = inject LedgerRuntime
    ensure runtime.cfg.tenant == LedgerCli.tenant
    ensure runtime.writer.id == "anomaly-writer"
    ensure runtime.statement_dir() == "inbound/statements"
    return {"tenant": runtime.cfg.tenant, "inbound_dir": runtime.statement_dir(),
            "model_id": runtime.writer.id, "dry_run": LedgerCli.dry_run}
```

Injection rules:

- `inject` resolves by `(type, qualifier)` in the active container.
- Ambiguous or missing bindings are compile errors for static entrypoints.
- The only lifetime is `singleton` (`provide`, component `lifetime`, `bind …
  lifetime`): the first result is reused; different arguments raise
  `SingletonConflict`. `transient`/`scoped(...)` and container `expose` are rejected.
- A container's `config C` line instantiates `C` on container entry.
- Config values are immutable during a run unless the declaration opts into
  policy-visible `config.reload` or `config.watch`.

## 15. Tap Collectors

`collector` declares typed side-channel aggregation for plotting, experiment
tracking, tracing, and instrumentation.

**Non-runnable signature/sketch.** Collector signature. MatchCandidate and ReconciliationDecision are application-owned types.

```text
collector ReconcileMetrics:
    candidate_score: f32 mode series retention ring(100_000)
    candidate: MatchCandidate mode bag retention ring(10_000)
    decision: ReconciliationDecision mode bag retention ring(50_000)
    export local
```

`|>` is the tap pipe. It records the left value and returns that same value:

**Non-runnable signature/sketch.** Tap-expression shape; bank/entry/candidate_score are application context and the enclosing row needs observe.record.

```text
score = candidate_score(bank, entry) |> ReconcileMetrics.candidate_score(
    bank_line_id=bank.id,
    ledger_entry_id=entry.id,
)
```

Tap rules:

- `left |> Collector.channel(args...)` has the same type and trust label as
  `left`.
- The channel type must accept the left value type.
- Taps add `observe.record`.
- Hot-path recording is bounded and non-interfering by default.
- Modes are `series`, `set` (dedup), `bag`, and `last` (newest only);
  retentions are `ring(N)` (evict oldest) and `limit(N)` (refuse past N, counted
  as `dropped`). `stack`/`histogram`/`counts`/`sample(...)` are rejected.
- `export local` is the only export (no sinks, no `path=`): the run writes
  `.sema/collectors/<Name>.json` with per-field `mode`, `count`, `dropped`, `values`.
- `|>` is reserved syntax, not user-overloadable operator sugar.

## 16. Native Parallelism

`parallel` is the explicit data-parallel form for finite collection transforms,
searches, and reductions. `parallel [...]` is the compact comprehension form when ordered
parallel map is all that is needed. `parallel stream` is parsed but rejected, not a Stream producer.

**Non-runnable signature/sketch.** Finite parallel expression inventory. lines/decide/xs come from the enclosing program; LANGUAGE §5.17 supplies a complete Line fixture.

```text
decisions = parallel lines map line => decide(line) limit 8 chunk 32
large = parallel lines find line => line.amount > 10
total = parallel lines reduce 0 with (acc, line) => acc + line.amount
kept = parallel xs filter x => 100 // x > 1 on_error skip
scores = parallel [decide(line) for line in lines]
```

Parallel rules:

- `=>` declares a typed lambda. Input types come from the iterable and output
  types come from the lambda body.
- Captures are immutable by default. Mutable shared state must be an explicit
  `Atomic[T]`, `Mutex[T]`, a collector tap, an event emission, or a declared
  reducer (there is no user-facing channel type in v0.1 — LANGUAGE.md Q12).
- The reference executor runs `parallel xs <op> f` sequentially in input order;
  `ordered`/`unordered`/`stable`, `limit n`, and `chunk n` are satisfied by
  construction (values must be positive integers). The only real concurrency is
  `parallel [agent(x) for x in xs]`, sized by `[scheduler] max_agent_parallel`.
- There are no worker profiles: `parallel … by <profile>` is a parse error and a
  `worker` suite is a check/load error.
- `on_error fail_fast` (default) raises `ParallelError` on the first failure;
  `collect` (`map` only) returns one `Ok`/`Err` per item in order; `skip`
  (`map`/`filter`) drops a failing item and journals `parallel.skip`.
- Deferred `spawn` work is owned by a callable or explicit `scope`; successful exit drains
  children in creation order. `task.join() -> Result[T, TaskError]` is the only result API;
  inspect `.cause` or use `join()?`. `join`, `cancel`, and `status` take zero arguments.
- Exhausted `supervise` fallback is an implicit return from the enclosing callable, evaluated once.
- `loop until ... max_iters n` requires a non-negative integer cap and raises
  `LoopExhausted{limit, iterations}` if no condition/break succeeds before exhaustion.

## 17. Events

`event` declares a typed domain signal; `emit` publishes under the `event.emit`
effect; `subscriber` is the static registration counterpart to `monitor`.
Canonical semantics: LANGUAGE.md §5.19.

**Complete executable project — `syntax-events`.** Save the Sema block as `src/main.sema` in a project with `sema.toml`; an empty manifest is sufficient. Create an empty `out/review.txt` in the fixture project before running (the parent directory must exist). Its assertions are acceptance criteria, not a claim of a run in this document.

```sema
event IncidentQuarantined:
    sem "An ingested item was blocked by a semantic guard"
    incident: str
    severity: int where value > 0
    tag: str = "triage"

def quarantine(incident: str, severity: int) -> None !{event.emit, fs.write("out/**")}:
    emit IncidentQuarantined(incident=incident, severity=severity)

subscriber quarantine_review on IncidentQuarantined:
    sem "Record quarantined incidents for analyst review"
    handle event !{fs.write("out/**")}:
        fs.write_text("out/review.txt", f"{event.tag}: {event.incident}")

def main() -> str !{event.emit, fs.read, fs.write("out/**")}:
    quarantine("sample-incident", 2)
    recorded = fs.read_text("out/review.txt")
    ensure recorded == "triage: sample-incident"
    return recorded
```

Event rules:

- An `event` holds fields and `sem` only. `emit` rejects unknown and missing
  required fields (`TypeError`), fills defaults (evaluated in the event's module),
  and checks field `where` refinements (`ContractViolation`, nothing delivered).
- A subscriber holds `sem` plus exactly one `handle [name] [!{row}]:`; `where`,
  `queue`, and extra handlers are rejected.
- `handle e !{row}:` confines the handler like a function row: `!{}` is pure,
  scoped entries keep their scope, `!{*}` is the wildcard; with no row the handler
  runs under the emitter's frame. Row entries take positional scopes only
  (`fs.write(path="x")` is a parse error).
- Payload trust label = meet of field labels at emission; emitting endorses nothing.
- Delivery is synchronous and journal-integrated, in subscriber declaration
  order; a handler failure is journaled `subscriber.error` and never reaches the
  emitter.
- Prelude lifecycle events (`Alert`, `MonitorVerdictChanged`, `HealEvent`,
  `ContainerStarted`, `PolicyDenied`) use this same construct.

## 18. Error Handling

No unwinding exceptions, no `raise`. Failures are typed `Error`-trait values in
`Result[T, E]` or sums; `expect`/`except` scrutinizes them; `?` propagates.
Canonical semantics: LANGUAGE.md §5.20.

**Non-runnable signature/sketch.** Error-handling signature/fragment. Statement/IngestError, parsers, reconciliation and path are application dependencies.

```text
def import_statement(path: Path) -> Result[Statement, IngestError] !{fs.read}:
    raw = fs.read_text(path)?
    stmt = parse_statement(raw)?
    return Ok(stmt)

expect rows = load_rows(path):
    reconcile(rows)
except ContractViolation as v:
    quarantine({"subject": path, "evidence": v})
```

Rules:

- `?` unwraps success or returns the typed failure from the enclosing function;
  propagation preserves blame and trust labels.
- `unwrap()` is a checked abort with blame; `@assure(gold)` rejects reachable
  `unwrap` like release builds reject reachable `todo`.
- `Option` values are `Some(x)`/`None` and are consumed by `match`, combinators,
  or `?` — never by identity tests (`is None` is not legal).
- `except E: pass` triggers the catch-and-swallow lint.

Flat by design — the mainstream vocabulary maps without nesting
(LANGUAGE.md §5.20/D37): try→`expect`, catch→`except` arms, finally→`with`
(§20 — release runs on failure too), rethrow→`?`, retry/repair→`supervise`/
decode-repair, delegate-to-another-party→`emit` a failure event. Prelude
combinators (no new syntax): `.or(default)` / `.or_else(f)` (discard is
journaled), `.map_err(f)` (error-type conversion at membranes),
`.context("...")` (readable frame on the propagation trace). Nested `expect`
beyond two levels is a style lint.

**Non-runnable signature/sketch.** Error-combinator signature. Ledger/Report/ReportError, rendering and rate adapters must be defined in a real host application.

```text
def snapshot(path: Path) -> Result[Report, ReportError] !{fs.read, model.embed}:
    raw    = fs.read_text(path).context("loading ledger snapshot")?
    ledger = parse[Ledger](raw).map_err(ReportError.malformed)?
    fx     = fetch_rates().or(cached_rates())      # fallback; discard journaled
    return Ok(render(ledger, fx))
```

## 19. Collections, Mutability, Traits

Summary of LANGUAGE.md §3.1/§3.8/§3.9 for example authoring:

- `list[T]`, `dict[K, V]`, `set[T]` with Python literals, comprehensions, and
  slicing; homogeneous only; `JsonValue` for dynamic data, exited at a typed
  struct boundary.
- Bindings are immutable by default; `mut x = ...` opts into rebinding/mutation.
  Structs and collections are reference-semantic: assignment aliases the aggregate.
- Augmented assignment `x += e` (also `-=`, `*=`, `/=`, `//=`, `%=`) is
  statement-only sugar for `x = x + e`: it needs `mut x` (or a parameter/loop
  variable) and raises `ImmutableBindingError` otherwise. Targets are a name,
  attribute, index, or slice (`c.n += 1`, `xs[i] *= 2`; the target is evaluated
  twice); `(a, b) += …`, `mut x += 1`, and `x: int += 1` are parse errors.
- `for x in xs:` iterates anything `Iterable` (including `Stream[T]`).
- Methods are `def` inside `struct`/`enum` bodies; traits declare required
  signatures (bodyless `def`), **default methods** (`def` with a body, grafted
  onto conformers that don't override), and `law` contracts. Conformance via
  header list (`struct X (Semantic, Mergeable):`) or `impl Trait for Type:`, and
  is checked — a missing required method is a `sema check` error (§3.9).
- **Supertraits**: `trait Ord (Eq):` — obligations and defaults flow down.
- **Bounded generics**: `def f[T: Ord](x: T)` / `[T: Eq + Ord]`; erased at
  runtime, the bound is the declared trait obligation.
- **Conditional expression**: `then if cond else else_` (chains right); the form
  default methods use, e.g. `other if self.less(other) else self`.
- **Trait objects**: a trait name in type position (`list[Renderer]`, `x: Shape`)
  is any conforming value, dispatched by runtime type — a heterogeneous
  collection behind one interface (open-world; `enum`+`match` is the closed-world
  dual). `value is Type` / `is not` tests concrete type or trait conformance
  (transitively), incl. built-ins (`x is int`).
- Standalone enums may carry payloads; `case Kind.variant(x):` destructures.
- **Booleans are lowercase** `true`/`false`; the empty value is `None`. `True`/
  `False`/`null` are undefined names — `sema check` and the runtime flag them
  with a fix-it.

## 20. Scoped Resources

`with <expr> as x:` binds resources with a zero-argument `release()` and explicit
effect row. `with policy(...)` and `with budget(...)` are explicit scope forms;
ordinary nonresource values are rejected rather than treated as aliases. Release
is deterministic, reverse-order, journaled; there are no destructors or affine escape
guarantees. Scoped model-assignment rebinding is not implemented. Canonical semantics:
LANGUAGE.md §5.21.

**Complete executable project — `syntax-resource-release`.** Save the Sema block as `src/main.sema` in a project with `sema.toml`; an empty manifest is sufficient. Its assertions are acceptance criteria, not a claim of a run in this document.

```sema
struct Lease:
    name: str
    def release() -> None !{fs.write}:
        fs.append("released.txt", self.name)
        return None

def use_lease() -> str !{fs.write}:
    with Lease(name="closed") as lease:
        return lease.name

def main() -> str !{fs.read, fs.write}:
    fs.write_text("released.txt", "")
    name = use_lease()
    ensure name == "closed"
    ensure fs.read_text("released.txt") == "closed"
    return name
```

## 21. Schemas And Structured Decode

There is no `schema` keyword: the `struct` is the schema — field `sem`/`where`/
`coerce by`, `invariant`, and struct-level `check semantics(...)` are the single
source of truth for both the program type and the model-facing wire schema. The
runtime owns the decode-and-repair loop; user code never writes the
parse → catch → re-prompt → merge round-trip. Canonical semantics: LANGUAGE.md §5.22.

- `parse[T](text, format=json)` — deterministic schema-aligned parse plus the
  full contract ladder; returns `Result[T, DecodeError]`; never calls the
  generator (row `!{}` unless the schema's contracts name judges).
- `decode[T](text, by=model, retries=3)` — `parse[T]` plus the bounded repair
  loop (adds `model.invoke`).
- `serialize(v, format=json)` — the deterministic inverse (pure `!{}`,
  byte-stable, declaration order, absent `Option`s omitted); round-trip is a
  checkable `law`. The same wire mapping serves `state`, journal, event
  payloads, and bridge lowering. Distinct from `flatten(v)` (embedding
  rendering, sorted keys).
- `simulate def ... -> T by m:` has decode built in; its `budget` clause bounds
  the repair pass. There is no `repair` clause (rejected: nothing read it).
- Repair ladder: R0 syntax → R1 shape (missing/unknown fields) → R2 types,
  `coerce by`, `where` refinements → R3 invariants plus calibrated
  `ensure semantics(...)`. Only the defects are fed back (minimal-diff field
  patch); the merged value re-runs the full ladder.
- Required on the wire = every non-`Option`, non-defaulted field; unknown
  fields are shape defects unless `extra=ignore`.
- Exhaustion (`retries`, enclosing `budget`, or an oscillating candidate) →
  typed `DecodeError` / `SimulationFailed` carrying the full repair transcript,
  plus the prelude event `RepairExhausted`.

**Non-runnable signature/sketch.** Clinical schema/extraction signature. parse_age and extractor must be real declared normalizer/model bindings; this is not a validated clinical application.

```text
struct Patient:
    sem "Structured patient record extracted from clinical notes"
    name: str sem "Patient legal name in Japanese script"
    age: int where 0 <= value <= 130 coerce by parse_age
    allergies: list[str]
    ward: Option[str]                       # optional on the wire

simulate def extract(note: str) -> Patient by extractor:
    sem "Extract structured patient data from the clinical note"
    budget model_calls=4, tokens=512
    ensure semantics("name is written in Japanese script", result.name, alpha=0.02)

def import_record(raw: str) -> Result[Patient, DecodeError]:
    return parse[Patient](raw)              # pure boundary: no model, no repair
```

## 22. Tests

`test "name": block` declares an authored verification entry point (LANGUAGE.md
§5.7). Assertions are statement-position `ensure` (sound) and `check` (graded)
— no separate assert vocabulary; `?` failure fails the test with the typed
error as evidence. Tests are module-private, excluded from release codegen,
executed by the verify engine under pinned seeds and record-replay handlers,
and gated by the same mutation-adequacy lint as synthesized tests. Red-verdict
counterexamples materialize back into `test` declarations
(`sema assure --materialize`).

**Non-runnable signature/sketch.** Authored-test syntax. incident_fixture/resources_fixture/dispatch are the real system-under-test dependencies, not passing stubs supplied here.

```text
test "dispatch prefers the nearest qualified resource":
    incident = incident_fixture(severity=Severity.high)
    plan     = dispatch([incident], resources_fixture())?
    ensure len(plan.assignments) == 1
    ensure plan.assignments[0].resource.distance_km <= 5.0
    check  semantics("the assignment rationale cites proximity", plan)
```

## 23. Reflection And Staged Code

Read-only reflection plus typed runtime code — all prelude surface, no new
keywords. Canonical semantics: LANGUAGE.md §5.23/D36.

- `reflect(T)` / `reflect(f)` → `TypeInfo`/`CallableInfo`: fields, `sem`
  descriptors, refinements, contracts, effect rows, judge identities, wire
  schema. Pure (`!{}`), read-only — no `setattr`, no monkey-patching, ever.
- Reflection values are `Semantic`, serializable, and carry a build-stable
  prompt rendering — they splice directly into `template`/`context` slots, so
  models can always be shown the schema and meaning of what they must produce.
- `Code[T]` — staged Sema code as data; `T` is a function type whose effect
  row statically bounds the staged code.
- `compile(candidate)` → `Result[Code[T], list[CompileDiag]]` — pure admission
  by the resident incremental compiler; endorses `untrusted → validated` at
  most.
- `c.run(args)` — row `{code.exec("<sandbox>")} ∪ row(T)`; needs an explicit
  policy grant; executes on the fuel-metered tier-0 interpreter (hot code
  escalates to JIT); contract-membraned at entry/exit; journaled and
  replay-exact. `run` sites cap at `checked`/`best_effort` — never inside
  `proved`.

**Complete executable project — `syntax-generated-scorer`.** Save the Sema block as `src/main.sema` in a project with `sema.toml`; use the manifest/context described below. Prerequisites: a real-model-enabled CLI and compatible GGUF/tokenizer assets installed at the manifest paths; generation is not mocked. Its assertions are acceptance criteria, not a claim of a run in this document.

```sema
model coder = model("scorer-writer")

struct Candidate:
    quality: f64

simulate def synthesize_scorer(spec: str) -> str !{model.invoke} by coder:
    sem "Return only complete Sema source, without Markdown: a typed def score(value: f64) -> f64 !{} that implements the requested policy."
    budget model_calls=4, tokens=2048
    ensure len(result) > 0

def rank(spec: str, candidates: list[Candidate]) -> list[f64] !{model.invoke, code.exec("scoring-sandbox")}:
    source = synthesize_scorer(spec)
    scorer = compile(source, sandbox="scoring-sandbox")?
    return parallel candidates map c => scorer.run(c.quality)

def main() -> list[f64] !{model.invoke, code.exec("scoring-sandbox")}:
    ranked = rank("Return value * 2.0.", [Candidate(quality=2.0), Candidate(quality=3.0)])
    ensure ranked == [4.0, 6.0]
    return ranked
```

**Named-real-context fragment — `syntax-generated-scorer/sema.toml` (TOML configuration, not standalone Sema).**

```toml
[models]
generate = "models/scorer.gguf"
tokenizer = "models/scorer-tokenizer.json"
```

## 24. Services

`service` declares a typed remote interface — the fourth membrane (bridge =
in-process foreign code, `ported` = translated, `native import` = bound
library, `service` = separate process/machine). The wire ABI is §21's mapping:
arguments `serialize`, results `parse[T]` with the full repair ladder, blame
crosses the wire, responses endorse `untrusted → validated` by passing it.
Canonical semantics: LANGUAGE.md §5.24/D38.

**Non-runnable signature/sketch.** Service interface/implementation design sketch. endpoints/Candidate/Ranked and concrete bodies are deployment context; ellipsis is not executable Sema.

```text
service Ranker at endpoints.ranker:        # symbolic endpoint; URL in config/deploy
    sem "Candidate ranking; stateless, deterministic"
    def score(c: Candidate) -> f32
    def rank(cs: list[Candidate], k: int) -> Ranked
    budget time=250ms

def shortlist(cs: list[Candidate]) -> Result[Ranked, ServiceError] !{net.connect("ranker")}:
    return Ranker.rank(cs, k=10)

impl Ranker:                               # providing the interface is an impl
    def rank(cs: list[Candidate], k: int) -> Ranked !{model.embed}: ...

container Prod:
    bind Ranker = remote                   # or `= local`: same call sites, no refactor
```

- Method rows derive `net.connect("<endpoint-name>")` — remoteness is visible
  and policy-confinable; rows are upper bounds, so an in-process `bind` simply
  never connects.
- Handshake checks wire-schema artifact hashes → typed `VersionSkew`, never
  silent field coercion.
- `ServiceError` = `Unreachable | DeadlineExceeded | Interrupted |
  Decode(DecodeError) | Denied | VersionSkew | Remote(E)` — `Remote(E)` is the
  peer's typed error with blame, origin, and journal ref intact; `?`/`expect`
  consume it like any local failure (`Interrupted` = a wire stream broken
  mid-flow, §25).
- `@idempotent` methods retry with backoff under `budget`; others are
  at-most-once. Wire defects vs a Sema peer → one defect-list round-trip.
- A service body has no `use protocol` line (a `ServiceDefinitionError`);
  multi-turn session checking is the `protocol.*` ops (LANGUAGE.md §5.12).

## 25. Streams And Pipelines

`Stream[T]` is the transport design for data that must never be resident all at once.
The unit doctrine makes the element the unit of meaning and framing runtime-owned.
The reference `stream def` executor currently collects eagerly: bounded residency,
lazy pulls, affine escape checks and the adapters below are design obligations, not
guarantees of that executor. `parallel stream` is rejected. Canonical semantics:
LANGUAGE.md §5.25/D39. The following sketch describes the intended transport.

**Non-runnable signature/sketch.** Lazy transport design sketch, not an implementation promise. open_csv/Row/Money/follow/feed/normalize and the audio service are design dependencies; current stream-def collection is eager.

```text
stream def rows(path: Path) -> Stream[Row] !{fs.read}:   # generator: lazy, pull-driven
    with open_csv(path) as f:
        while f.has_next():
            yield f.next_row()                           # suspends until pulled

def totals(path: Path) -> Money !{fs.read}:
    mut sum = Money.zero
    for batch in rows(path).batch(4096):                 # 100 GB file, O(batch) resident
        sum = sum + batch_total(batch)
    return sum

clean = (follow(feed)                                    # pipeline design: not a prelude API
    .filter(a => a.lang == "en", label="english")
    .distinct(within=10_000, label="dedupe")
    .map(normalize)
    .window(size=256, stride=256))

service Transcriber at endpoints.stt:
    def feed(a: Stream[Result[Window[AudioFrame], ServiceError]]) -> Stream[Result[Segment, ServiceError]]
    budget time=30s                                        # bounds inter-element gaps
```

- Stream generators and service transports are separate surfaces; the reference executor
  does not implement `parallel stream` stages and rejects that spelling explicitly (§16).
- Intended transport adapters (not the eager reference executor’s API): `map`/`filter`/`flat_map`/`scan`/`take`/
  `take_while`/`distinct(within=)`/`batch(n)`/`window(size=, stride=, by=)`/
  `lift()`/`buffer(n)`/`collect()`. Grouping/sorting are bounded-scope: on
  `list` and inside windows/batches only — fix-it says "window first".
- Fallibility lives in the element type: `Stream[Result[T, E]]`. Terminator
  law: a broken stream yields exactly one terminal `Err`, never a silent stop.
  Wire rule: streams crossing `service` boundaries must carry
  `Result[U, E]` elements with `ServiceError` convertible into `E`.
- In the transport design, stream values are affine scoped resources: consumed once, cancelled at scope
  exit, cancellation crosses the wire. Not `async` — no colored functions.
- `decode[Stream[U]]` = element-granular structured decode: each element runs
  the full §21 ladder as it completes; a failed element is an in-band `Err`.
- Bounded-memory law: O(queue + window) per stage regardless of stream length;
  `collect()` is the one explicit materialization point.

## 26. Debugging

Debugging is a view over the journal: post-mortem omniscient, deterministic
(model calls replay from the record), one snapshot format for humans and
models. Canonical semantics: LANGUAGE.md §5.26/D40.

**Non-runnable signature/sketch.** Debug marker shape inside an intentionally omitted reconciliation body; ellipsis is not runnable Sema.

```text
def reconcile(lines: list[BankLine]) -> Report !{model.embed}:
    breakpoint                                 # marker; inert unless a session attaches
    scores = parallel [score(l) for l in lines]
    breakpoint when semantics("the score distribution looks degenerate", scores)
    ...
```

- `breakpoint` is a marker, not an effect: nothing in the row, zero cost
  unattached; *attaching* (`sema debug`) is the governed, journaled act.
- `breakpoint when <expr>` = predicate guard; `when semantics(...)` = semantic
  breakpoint — judge runs on the session's budget, no α obligation.
- `DebugSnapshot` (prelude, prompt-ready): frames + bindings with trust labels,
  journal tail, policy meet, budget/lane state, pipeline stage table;
  trust-aware redaction; `text f"{snap}"` hands it to a model as a value.
- Pipelines: per-stage in/out/dropped/latency counters always on; debug profile
  samples drop digests — `sema debug why <digest>` answers "which filter ate my
  element" with stage, predicate span, and full lineage. Stage breakpoints are
  session-side (`sema debug break --stage dedupe`), no code edits.
- Time travel: `sema debug replay --to <anchor|span|stage>`; backwards stepping
  is a cursor move. State edits fork a debug-tainted branch, excluded from
  verification evidence, monitor history, and RLVR export.

## 27. Logging And Console

A log record is a typed prelude event on the events bus (§17): journaled,
replayable, interceptable, and routed purely by configuration. No new grammar —
`log.*`/`print` are prelude calls, `@log`/`@trace` use the existing decorator
production. Canonical semantics: LANGUAGE.md §5.27/D41.

**Non-runnable signature/sketch.** Logging/decorator signatures; domain bodies and escalation event are omitted. Ellipses are not implementations.

```text
def reconcile(lines: list[BankLine]) -> Report !{model.embed, observe.record}:
    log.info("reconcile started", count=len(lines))   # namespace = module, automatic
    log.debug(f"first line {lines[0].id}")            # rendering deferred to sinks
    print(f"processed {len(lines)} lines")            # print = console-routed level

@log(level=debug)          # entry/exit/duration/outcome; args/result as digests
def score(l: BankLine) -> f32 !{model.embed, observe.record}: ...

@trace                     # journal span; sema top + OTel exporter project it
def settle(batch: list[Report]) -> None !{db.write, observe.record}: ...

subscriber intercept on log.Record:      # interception = §17 events
    handle r !{event.emit}:
        if r.level in ["warn", "error"]:
            emit ops.Escalation(record=r)
```

- Levels: `trace | debug | info | warn | error` + `print` + `alert` (the
  `alert(...)` sugar emits `Alert` on the bus too). Per-namespace thresholds in
  config: `[log] level."finops.reconcile" = "debug"`.
- Effects: `observe.record` on the call site (same op as taps, §15);
  `observe.export` at sink boundaries, policy-gated per sink. `!{}` code cannot
  print — fix-its offer the row edit, a tap, or the debug plane (§26).
- Masking default-on, two honest tiers: sound (secret-labeled values /
  `Secret[T]` → `⟨redacted:name⟩` in every sink; disclosure = journaled policy
  grant) + best-effort credential scrubber (`scrubbed=true` flag). Disabling is
  itself a journaled policy grant.
- Zero-config defaults: dev = pretty console (warn+ → stderr); server = rotated
  JSONL streams rendered via §21's `serialize` — one wire mapping, no bespoke
  log format.
- Routing is config, never redefinition: add `[log.sink.otel] endpoint=...`,
  file/socket/webhook sinks, or re-route `print` — code unchanged. Sinks are
  projections of the journal (RUNTIME §6.5), which was always recording.

## 28. Equations — Native Mathematical Formalism

One construct: `equation` opens a block where math notation is the syntax,
lowered to native Rust kernels (autodiff, numeric integration, optimizers,
dense linear algebra). Unicode and ASCII spellings are token-equivalent.
Canonical semantics: LANGUAGE.md §5.28/D42; operator inventory:
FUNDAMENTAL_MATHEMATICAL_OPERATORS.md.

**Complete executable project — `syntax-ridge-loss`.** Save the Sema block as `src/main.sema` in a project with `sema.toml`; an empty manifest is sufficient. Its assertions are acceptance criteria, not a claim of a run in this document.

```sema
equation ridge_loss(w: Vec[f64], X: Matrix[f64], y: Vec[f64], lam: f64, n: int) -> f64:
    L(v) := (1/n) * Σ_{i ∈ 0..n} (⟨X[i], v⟩ - y[i])^2 + lam * ‖v‖_2^2
    return L(w)

equation fit(X: Matrix[f64], y: Vec[f64], n: int, width: int) -> Approx[Vec[f64]]:
    return argmin_{w ∈ Reals(width)} ridge_loss(w, X, y, 0.01, n) s.t. ‖w‖_1 ≤ 10.0

def step(w: Vec[f64], X: Matrix[f64], y: Vec[f64], lr: f64, n: int) -> any !{}:
    equation:
        g := ∇ridge_loss(w, X, y, 0.01, n)
        next_w := w - lr * g
    return next_w

def main() -> any !{}:
    equation:
        objective := ridge_loss([1.0, 2.0], [[1.0, 0.0], [0.0, 1.0]], [0.0, 0.0], 0.1, 2)
    ensure objective == 3.0
    return objective
```

- Families: quantifiers `∀/∃/∃!` (`forall`/`exists`); big ops `Σ Π ⋃ ⋂ ∫`
  (`sum(i in D)`, `integral(a, b) f(x) dx`); calculus `∇ ∂f/∂x d/dx ∇² Δ`
  (forward autodiff — exact, never symbolic-guessed); optimization
  `min/max/argmin/argmax/sup/inf` with `_{binder}` and `s.t.`/`subject to`
  tails; sets `∈ ∉ ⊆ ⊂ ∪ ∩ setminus` + `{ x ∈ D : P(x) }`; logic
  `¬ ∧ ∨ ⊕ ⇒ ⇔`; `⟨x,y⟩`, `‖x‖_p`, `|x|`, `^T`, postfix `!`, `C(n,k)`,
  `⊙ ⊗ ∘`; `E[X]`, `Var`, `D_KL(p ‖ q)`, `H(p)`; `Fix(f, x0)`, `lim(x -> a)`.
- Purity: equation bodies derive `!{}`; effectful/generative calls inside are
  compile errors. Inside blocks `^` is power. `≤ ≥ ≠` also work in ordinary
  Sema code.
- Honesty: quantifier domains must be finite (unbounded → compile error,
  Q19); iterative-solver results are `Approx[T]` (`.value`, `.residual`,
  `.converged`, method provenance journaled); atlas operators without v0
  kernels fail compile-time with `math.NotImplemented` naming the atlas
  section.
- Sub-grammar artifact: `grammar/math.ebnf`.

## 28a. Quantities And Units

Native units of measure (LANGUAGE.md §5.55). A unit glued to a number is a
quantity literal; compound units go through a unit-expression string or
`Quantity[...]` type; equations take plain numbers.

**Complete executable project — `syntax-quantities`.** Save the Sema block as `src/main.sema` in a project with `sema.toml`; an empty manifest is sufficient. Its assertions are acceptance criteria, not a claim of a run in this document.

```sema
from std.units import kT, celsius

def flux(d: Quantity[m^2/s], gradient: Quantity[M/m]) -> Quantity[mol/(m^2*s)] !{}:
    return d * gradient * -1.0

def main() -> list[any] !{}:
    d = Quantity(2.16e-10, "m^2/s")            # unit expression: * · space / ^int ()
    r = 2.5nm + 3Å                             # prints in the left unit: 2.8 nm
    v = -70mV                                  # unary minus on a literal
    k_on = Quantity(1e8, "M^-1*s^-1") * 5uM    # 500 1/s (no Hz rendering)
    t = celsius(37.0)                          # 310.15 K (Celsius is affine, never a unit)
    ensure abs(r.value_in("nm") - 2.8) < 0.000000001
    ensure abs(k_on.value_in("1/s") - 500.0) < 0.000000001
    ensure abs(t.to_celsius() - 37.0) < 0.000000001
    return [d.to("um^2/s"), d.value_in("um^2/s"), r, v, k_on, kT(t), t.to_celsius(), 9.81m / 1s^2]
```

- Symbols: exact symbol first (`m` metre, `M` molar, `min`, `mol`, `cd`,
  `Pa`, `h`), else one SI prefix + unit (`mM`, `Mm`, `ms`, `kDa`, `µM`/`uM`).
- `+ - < ==` need one dimension (`DimensionError: cannot add length (m) to
  time (s)`); `* /` combine; dimensionless results are floats.
- `math.sqrt` halves exponents; other `math` functions need a plain number.
- Equations: pass `x.value_in("nm")`, rebuild with `Quantity(y, "nm")`.

## 29. Native Agents And Durable Circuits

`agent` and `circuit` are soft declaration keywords; they remain legal ordinary
identifiers outside a declaration head. An agent is function-shaped but requires
typed I/O and `by`; its effects are derived from the model and `use tools` list.
A circuit is function-shaped ordinary SEMA whose calls, `parallel`, `spawn`, values,
branches, and loops define a durable work graph.

**Non-runnable signature/sketch.** Agent/circuit signatures. Brief/Evidence/Goal/Report, model and tool/writer definitions belong to an enclosing research project, not implicit prelude bindings.

```text
agent researcher(brief: Brief) -> Evidence by models.researcher:
    sem "Collect attributable evidence"
    use tools [search, fetch]
    budget model_calls=8, tokens=12_000
    ensure len(result.sources) > 0

circuit synthesize(goal: Goal) -> Report !{model.invoke, agent.spawn}:
    budget agent_calls=12, spawn_depth=2, model_calls=48, tokens=120_000
    evidence = parallel [researcher(question) for question in goal.questions]
    return (spawn writer(evidence)).join()?
```

Budgets use one vocabulary everywhere (`agent`/`circuit`/`simulate def` clauses,
`with budget(...)`, the `std.agents` `Budget` record): `model_calls`, `tokens`,
`agent_calls`, `spawn_depth`, and `time` (a duration literal such as `90s`;
`simulate def` takes only `model_calls`/`tokens`/`time`). An absent key is
uncapped; exhaustion raises `BudgetExceeded{dimension, limit, spent}` before the
call or spawn; nested caps are `min(child, parent remaining)`. At `assure silver`
agents need `model_calls`, agent-invoking constructs need `agent_calls`, spawning
ones need `spawn_depth`. Table: LANGUAGE.md §5.54 "Budgets".

`compile(source, under=envelope)` admits a generated agent only inside the
envelope. Its `.run(input)` site needs both `code.exec` and `agent.spawn`.

## 30. Grammar Excerpt

**Non-runnable foreign/signature sketch.** EBNF grammar, a foreign meta-language specification rather than executable Sema.

```ebnf
file            = { statement } ;
statement       = import_stmt | ported_import | native_import | def | ported_def
                | agent_decl | circuit_decl
                | operator_decl | bridge_decl | template_decl | context_decl
                | args_decl | config_decl | container_decl | component_decl | provide_decl
                | collector_decl | struct | enum_decl | trait_decl | impl_decl
                | model_decl | policy_decl | policy_attach | service_decl
                | monitor_decl | protocol_decl | event_decl | subscriber_decl
                | sem_decl | assure_decl | test_decl
                | match_stmt | with_stmt | expect_stmt | supervise_stmt | solve_stmt
                | scope_block | yield_stmt
                | breakpoint_stmt | simple_stmt ;

import_stmt     = [ "pub"? ] ( "import" qualified_name [ "as" IDENT ]
                | "from" qualified_name "import" IDENT [ "as" IDENT ]
                  { "," IDENT [ "as" IDENT ] } ) NEWLINE ;

struct          = [ "pub"? ] "struct" IDENT [ type_params ] [ "(" trait_list ")" ] ":" NEWLINE INDENT
                  { field_decl | contract_clause | sem_decl | def | const_bind } DEDENT ;
enum_decl       = [ "pub"? ] "enum" IDENT [ type_params ] [ "(" trait_list ")" ] ":" NEWLINE INDENT
                  { variant_decl | sem_decl | def } DEDENT
                | "enum" IDENT ":" IDENT { "|" IDENT } ;            (* inline sugar *)
type_params     = "[" IDENT { "," IDENT } "]" ;                     (* generics, erased §5.29 *)
variant_decl    = IDENT [ "(" params ")" ] NEWLINE ;
trait_decl      = [ "pub"? ] "trait"? IDENT ":" NEWLINE INDENT
                  { def_sig | law_clause | sem_decl | "sem"? STRING NEWLINE } DEDENT ;
law_clause      = "law" IDENT ":" expr NEWLINE ;
impl_decl       = "impl" IDENT "for" type ":" NEWLINE INDENT { def } DEDENT ;
trait_list      = IDENT { "," IDENT } ;
const_bind      = IDENT "=" expr NEWLINE ;
field_decl      = IDENT ":" type [ "sem" STRING ] [ "where" expr ]
                  [ "coerce" "by" qualified_name ] NEWLINE ;

def             = { decorator } [ "pub"? ] [ "simulate" ] [ "stream"? ] [ "mut"? ]
                  "def" IDENT [ type_params ] "(" [ params ] ")" [ "->" type ] [ "!" effect_row ]
                  [ "by" expr ] ":" block ;
agent_decl      = { decorator } [ "pub"? ] "agent" IDENT [ type_params ]
                  "(" [ params ] ")" "->" type "by" expr ":" agent_block ;
agent_block     = NEWLINE INDENT { "sem"? STRING NEWLINE
                  | "use" "tools" list_expr NEWLINE
                  | "use" ( "template" | "context" ) call_expr NEWLINE
                  | "budget" kwargs NEWLINE | contract_clause } DEDENT ;
circuit_decl    = { decorator } [ "pub"? ] "circuit" IDENT [ type_params ]
                  "(" [ params ] ")" "->" type [ "!" effect_row ] ":" block ;
params          = param { "," param } ;
param           = [ "*" | "**" ] IDENT [ ":" type ] [ "=" expr ] ;   (* *args / **kwargs §5.29 *)
operator_decl   = { decorator } [ "simulate" ] "operator" operator_head
                  "(" [ params ] ")" [ "->" type ] [ "!" effect_row ]
                  [ "by" expr ] ":" block ;
operator_head   = operator_token ;
operator_token  = "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "<<"
                | ">>" | "==" | "~=" ;
block           = simple_stmt { ";" simple_stmt } NEWLINE          (* inline suite *)
                | NEWLINE INDENT { contract_clause | statement } DEDENT ;
contract_clause = ( "require" | "ensure" | "invariant" ) expr NEWLINE
                | "check" expr NEWLINE
                | "sem"? STRING NEWLINE
                | "budget" kwargs NEWLINE     (* top-level line of agent/circuit/simulate def only *)
                | "use" ( "template" | "context" ) call_expr NEWLINE ;

effect_row      = "{" [ effect { "," effect } ] "}" ;   (* `!{}` = pure; `!{*}` = all *)
effect          = "*"                                    (* all-effects wildcard, §3.6 *)
                | ("model" | "fs" | "net" | "proc" | "code" | "memory" | "db"
                | "env" | "config" | "observe" | "event" | "policy" | "package"
                | "ui" | "human") "." IDENT [ "(" [ args ] ")" ]
                | "clock" | "random" | "ffi.call" ;

match_stmt      = "match" expr ":" NEWLINE INDENT { case_clause } DEDENT ;
case_clause     = "case" pattern [ "if" expr ] ":" block ;
pattern         = or_pattern ;
or_pattern      = base_pattern { "|" base_pattern } ;
base_pattern    = "_" | literal_pattern | regex_pattern | struct_pattern | enum_pattern
                | tuple_pattern | bind_pattern ;
literal_pattern = NUMBER | STRING | "true" | "false" ;
struct_pattern  = qualified_name "(" [ IDENT "=" pattern { "," IDENT "=" pattern } ] ")" ;
enum_pattern    = qualified_name [ "(" pattern { "," pattern } ")" ] ;
tuple_pattern   = "(" pattern { "," pattern } ")" ;
bind_pattern    = IDENT ;
regex_pattern   = "re" STRING ;
destructure     = pattern "=" expr NEWLINE ;        (* irrefutable patterns only *)
template_expr   = ( "f" | "sql" ) STRING ;
validate_expr   = "validate" expr ":" block ;
with_stmt       = "with" ( "policy" "(" expr ")"
                         | qualified_name "=" expr
                         | expr [ "as" IDENT ] ) ":" block ;
expect_stmt     = "expect" ( semantics_pred | IDENT "=" expr | expr ) ":" block
                  { "except" IDENT [ "as" IDENT ] ":" block } ;
try_expr        = expr "?" ;
comprehension   = "[" expr "for" pattern "in" expr [ "if" expr ] "]"
                | "{" expr ":" expr "for" pattern "in" expr [ "if" expr ] "}"
                | "{" expr "for" pattern "in" expr [ "if" expr ] "}" ;
list_comp       = "[" expr "for" pattern "in" expr [ "if" expr ] "]" ;
mut_bind        = "mut" IDENT [ ":" type ] "=" expr NEWLINE ;
                  (* plain bindings admit the same optional ":" type annotation *)
aug_assign      = ( IDENT | mutation_target ) ( "+=" | "-=" | "*=" | "/=" | "//=" | "%=" )
                  expr NEWLINE ;      (* sugar for target = target op expr, §3.8 *)

template_decl   = "template" IDENT "(" [ params ] ")" "->" prompt_type ":"
                  template_block ;
template_block  = NEWLINE INDENT { template_item | contract_clause | statement } DEDENT ;
template_item   = "role" role_name ":" template_block | "text" text_expr NEWLINE   (* template bodies only *)
                | "use" "template" call_expr NEWLINE ;
text_expr       = STRING | "f" STRING ;
role_name       = "system" | "developer" | "user" | "assistant" | "tool" | "data"
                | IDENT ;
prompt_type     = "Prompt" "[" type "]" ;

context_decl    = "context" IDENT ":" NEWLINE INDENT { context_item } DEDENT ;
context_item    = "state" IDENT { "|" IDENT } NEWLINE   (* first state is initial *)
                | "slot" IDENT "=" expr NEWLINE
                | "transition" IDENT "->" IDENT "on" call_sig ":"
                  context_block ;
context_block   = NEWLINE INDENT { "replace" "slot" IDENT "=" expr NEWLINE
                  | "ensure" expr NEWLINE | "check" expr NEWLINE } DEDENT ;

sem_decl        = "sem"? qualified_name "=" STRING NEWLINE ;
model_decl      = "model"? IDENT "=" "model" "(" args ")" NEWLINE ;

args_decl       = "args" IDENT ":" NEWLINE INDENT { arg_item } DEDENT ;
arg_item        = IDENT ":" type "=" ( "option" | "flag" ) "(" args ")" NEWLINE ;

config_decl     = "config" IDENT ":" NEWLINE INDENT { config_item } DEDENT ;
config_item     = "source" config_source NEWLINE
                | config_field | contract_clause ;
config_field    = IDENT ":" ( config_leaf | config_block ) ;
config_leaf     = type [ "=" expr ] [ "sem" STRING ] [ "where" expr ] NEWLINE ;
config_block    = NEWLINE INDENT { config_item } DEDENT ;
config_source   = ( "yaml" | "json" | "toml" ) expr [ "optional" ]
                | "env" "prefix" STRING
                | "cli" expr ;

container_decl  = "container" IDENT ":" NEWLINE INDENT { container_item } DEDENT ;
container_item  = "args" IDENT NEWLINE
                | "config" IDENT NEWLINE
                | "bind" type [ "named" STRING ] [ "=" expr ] [ "lifetime" lifetime ] NEWLINE ;
component_decl  = "component" IDENT ":" NEWLINE INDENT { component_item } DEDENT ;
component_item  = "lifetime" lifetime NEWLINE
                | "inject" ":" NEWLINE INDENT { inject_field } DEDENT
                | sem_decl | def ;
inject_field    = IDENT ":" type [ "named" STRING ] [ "=" expr ] NEWLINE ;
provide_decl    = "provide" IDENT "(" [ params ] ")" "->" type
                  [ "lifetime" lifetime ] ":" block ;
lifetime        = "singleton" ;
inject_expr     = "inject" type [ "named" STRING ] ;

collector_decl  = "collector" IDENT ":" NEWLINE INDENT { collector_item } DEDENT ;
collector_item  = IDENT ":" type [ "mode" collector_mode ] [ "retention" retention ] NEWLINE
                | "export" "local" NEWLINE ;
collector_mode  = "series" | "set" | "bag" | "last" ;
retention       = ( "ring" | "limit" ) "(" INT ")" ;     (* N > 0 *)
tap_expr        = expr "|>" collector_sink ;
collector_sink  = qualified_name [ "(" [ args ] ")" ] ;

(* no worker profiles: concurrency is `[scheduler] max_agent_parallel` (D153) *)
parallel_expr   = "parallel" expr parallel_op lambda_expr [ parallel_opts ]
                | "parallel" expr "reduce" expr "with" lambda_expr [ parallel_opts ]
                | "parallel" "stream" expr "map" lambda_expr [ parallel_opts ]
                | "parallel" list_comp ;
parallel_op     = "map" | "filter" | "find" | "any" | "all" ;
parallel_opts   = [ parallel_merge ] [ "limit" expr ]
                  [ "chunk" expr ] [ "on_error" parallel_error ] ;
parallel_merge  = "ordered" | "unordered" | "stable" ;
parallel_error  = "fail_fast" | "collect" | "skip" ;
lambda_expr     = IDENT "=>" expr | "(" [ params ] ")" "=>" expr
                | "lambda" [ IDENT { "," IDENT } ] ":" expr ;        (* §5.29 *)
list_expr       = "[" [ list_elem { "," list_elem } ] "]" ;
list_elem       = "..." expr | expr ;                                (* spread §5.29 *)

sim_expr        = expr "~=" expr [ "with" kwargs ] ;                (* semantic equality *)
sem_binop       = expr sem_op expr | expr "~" "[" expr "]" ;        (* §5.30 *)
sem_op          = "~<" | "~>" | "~<=" | "~>=" | "~!="               (* ordering / inequality *)
                | "~+" | "~-"                                       (* combine / remove *)
                | "~" "in"                                          (* semantic membership *)
                | "~" "and" | "~" "or" | "~" "xor" ;               (* semantic logic gates *)
sem_unop        = "~" "not" expr ;                                  (* semantic negation *)
logic_op        = expr ( "and" | "or" | "xor" ) expr | "not" expr ; (* strict boolean *)
bit_op          = expr ( "&" | "|" | "^" | "<<" | ">>" ) expr | "bitnot" expr ;
arith_op        = expr ( "+" | "-" | "*" | "/" | "%" ) expr        (* §5.29 *)
                | expr "**" expr ;                                  (* power, right-assoc, tighter than * *)
semantics_pred  = "semantics" "(" STRING { "," expr } [ "," kwargs ] ")" ;
(* `~` is the semantic sigil: `xs ~[q]`, `a ~< b`, `a ~+ b`, `a ~in b`, `a ~and
   b`, `~not a`, etc. all derive `model.invoke`. Bitwise NOT is `bitnot` (since
   `~` is reserved for semantics); strict boolean xor is `xor`. Semantic
   primitives are the `semantic.<verb>(subject, query, ...)` namespace
   (filter/rank/map/extract/summarize/translate/choose/query/combine/correct/
   unique/similar/select). A type controls its semantic representation via the
   coercion protocol — methods `sem_text(self) -> str` and/or `embed(self) ->
   Embedding` (§5.30); pipelines attach via `with pipeline(pre=[..], post=[..])`. *)

policy_decl     = "policy" IDENT ":" NEWLINE INDENT { policy_rule } DEDENT ;
policy_attach   = "policy" "attach" IDENT NEWLINE ;     (* module-level attachment, §5.8 *)
policy_rule     = policy_single | policy_group | example_single | example_group
                | "justification" STRING NEWLINE ;
policy_single   = "allow" effect_list [ "except" except_list ] NEWLINE
                | "forbid" [ "cap" ] effect_list [ "except" except_list ] NEWLINE ;
policy_group    = "allow" ":" NEWLINE INDENT
                  { effect_list [ "except" except_list ] NEWLINE } DEDENT
                | "forbid" [ "cap" ] ":" NEWLINE INDENT
                  { effect_list [ "except" except_list ] NEWLINE } DEDENT ;
effect_list     = effect { "," effect } ;
except_list     = ( effect | STRING ) { "," ( effect | STRING ) } ;
(* no `deny` rule, `where` predicate, or `budget` row: check/load errors (D152) *)
example_single  = "example" ( "allow" | "deny" ) ":" expr NEWLINE ;
example_group   = "examples" ":" NEWLINE INDENT { example_case } DEDENT ;
example_case    = ( "allow" | "deny" ) ":" NEWLINE INDENT { expr NEWLINE } DEDENT ;

monitor_decl    = "monitor"? IDENT "on" qualified_name ":" NEWLINE INDENT
                  [ "capture" expr_list NEWLINE ]
                  [ "test" "conformal_martingale" "(" [ "alpha" "=" FLOAT ] ")" NEWLINE ]
                  { "on" ( "drifted" | "undecided" ) ":" block } DEDENT ;

supervise_stmt  = "supervise" IDENT ":" NEWLINE INDENT   (* statement inside a def body *)
                  { "restart" kwargs NEWLINE              (* limit=, window= *)
                  | "fallback" expr NEWLINE
                  | "heal" kwargs ":" heal_block          (* attempts=, window= *)
                  | statement } DEDENT ;
heal_block      = NEWLINE INDENT { "require" expr NEWLINE }
                  [ "rollout" IDENT { "->" IDENT } NEWLINE ] DEDENT ;
solve_stmt      = "solve" [ "all" ] ":" NEWLINE INDENT
                  { "var" IDENT "in" expr NEWLINE | "constraint" expr NEWLINE } DEDENT ;

event_decl      = [ "pub"? ] "event"? IDENT ":" NEWLINE INDENT
                  { field_decl [ "=" expr ] | sem_decl | "sem"? STRING NEWLINE } DEDENT ;
emit_stmt       = "emit" qualified_name "(" [ args ] ")" NEWLINE ;
subscriber_decl = "subscriber"? IDENT "on" qualified_name ":" NEWLINE INDENT
                  [ "sem"? STRING NEWLINE ]
                  "handle" [ IDENT ] [ "!" effect_row ] ":" block DEDENT ;

ported_def      = "ported"? "def" IDENT "(" [ params ] ")" [ "->" type ]
                  "from" STRING ":" ported_block ;
ported_block    = NEWLINE INDENT { contract_clause } DEDENT ;
ported_import   = "ported"? "import" STRING "as" IDENT NEWLINE ;
native_import   = "native"? "import" ( qualified_name | STRING ) [ "as" IDENT ] NEWLINE ;
bridge_decl     = "bridge" bridge_mode IDENT [ "from" STRING ] ":" NEWLINE
                  INDENT { bridge_expose | foreign_block | bridge_meta } DEDENT ;
bridge_mode     = "python.inline" | "python.isolated" | "js.component"
                | "js.host" | "node.host" | "c.abi" | "cpp.abi" ;
bridge_expose   = "expose" def
                | "expose" ":" NEWLINE INDENT { def } DEDENT ;
foreign_block   = "begin" IDENT NEWLINE foreign_text "end" IDENT NEWLINE ;
bridge_meta     = ( "deps" STRING | "link" STRING kwargs | "checksum" STRING
                | "symbol" STRING ) NEWLINE ;

scope_block     = "scope" ":" block ;
spawn_expr      = "spawn" call_expr ;
protocol_decl   = "protocol"? IDENT ":" NEWLINE INDENT { proto_transition } DEDENT ;
proto_transition= IDENT ":" type "->" IDENT { "|" IDENT } NEWLINE ;

assure_decl     = "assure"? ( "bronze" | "silver" | "gold" ) NEWLINE ;
test_decl       = "test"? STRING ":" block ;            (* verification entry point, §5.7 *)
service_decl    = [ "pub"? ] "service"? IDENT "at" expr ":" NEWLINE INDENT
                  { def_sig | sem_decl | "sem"? STRING NEWLINE
                  | "budget" kwargs NEWLINE } DEDENT ;
yield_stmt      = "yield" expr NEWLINE ;                (* stream def bodies only, §5.25 *)
breakpoint_stmt = "breakpoint"? [ "when" ( semantics_pred | expr ) ] NEWLINE ;  (* §5.26 *)
equation_decl   = "equation"? IDENT "(" [ params ] ")" [ "->" type ] ":" eq_block ;
equation_stmt   = "equation"? ":" eq_block ;             (* bindings flow outward, §5.28 *)
eq_block        = NEWLINE INDENT { eq_item } DEDENT ;
eq_item         = IDENT [ "(" [ params ] ")" ] ":=" math_expr NEWLINE
                | "return" math_expr NEWLINE
                | math_expr NEWLINE ;
(* math_expr is the §5.28 notation: quantifiers ∀/∃/∃! with `x ∈ D :` binders,
   big operators Σ Π ⋃ ⋂ ∫ with _{binder} and ^{bound}, ∇/∂/d-dx/∇²/Δ,
   min/max/argmin/argmax/sup/inf with binder subscripts and `s.t.` constraint
   lists, ‖·‖_p, ⟨·,·⟩, |·|, set builder { x ∈ D : P }, ∪ ∩ \ ∈ ⊆, ¬ ∧ ∨ ⊕ ⇒ ⇔,
   `^` as power, postfix `!` and `^T`, `:=` definitions, ranges a..b. ASCII
   spellings (forall, exists, sum, prod, integral, grad, norm, inner, ...) are
   token-equivalent. Machine-readable sub-grammar: grammar/math.ebnf. *)
```


The full grammar is a Phase-0 generated artifact. This excerpt names the syntax
the examples are allowed to use.
