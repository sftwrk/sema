# Sema Syntax Reference

> Status: authoring reference for the design corpus. `LANGUAGE.md` remains the
> semantic authority; this file makes the surface syntax concrete enough for
> example review and future `sema spec check` fixtures.

## 1. File Shape

Sema uses Python-style indentation and soft keywords. A file is a module; a file may
contain imports, models, structs, enums, traits, policies, functions, operators, events,
subscribers, monitors, protocols, and supervision scopes.

```sema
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

```sema
struct CustomerInput:
    sem "Customer intake record received from a public boundary"
    name: str sem "Customer display name, not a legal identity proof"
    age: int sem "Customer age in whole years" where 0 <= value <= 130
    check semantics("fields describe one internally coherent customer intake",
                    self, alpha=0.02)
```

Field syntax:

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

```sema
struct IntakeProfile:
    age: int sem "Human age; accepts numerals or spelled-out English" where 0 <= value <= 130 coerce by parse_age

simulate def parse_age(raw: str) -> int by normalizer:
    sem "Extract the age expressed by raw text as a whole number of years"
    budget tokens=32, time="1s"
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

```sema
def normalize(scores: list[f32]) -> list[f32]:
    require len(scores) > 0
    ensure all(0.0 <= s <= 1.0 for s in result)
    check semantics("result preserves ranking order", scores, result, alpha=0.01)
```

`require`, `ensure`, and `invariant` are blocking. `check` carries graded
evidence and can make a verification result amber rather than green.

Statement-position clauses are the assertion vocabulary — including the
semantic assert (LANGUAGE.md §5.4/D35). There is no `assert` keyword: the
token is reserved and rejected with a fix-it to `ensure`/`check`.

```sema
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

```sema
pub def is_serious(e: AdverseEvent) -> bool !{}:        # exported: the row is contract
    return e.seriousness == Seriousness.death

def transcribe(p: str) -> str !{proc.run, fs.read}:    # exactly these caps
    return python.call("sema_lang_sdk.stt", "transcribe", [p])
```

## 4. Semantic Operators

Sema supports operator definitions as typed declarations. They are the native
successor to library-level overloaded operators on a wrapper value, but with compiler-visible
effects, contracts, policy, monitors, and honest graded postconditions.

Deterministic overload:

```sema
operator +(left: Money, right: Money) -> Money:
    require left.currency == right.currency
    return Money(currency=left.currency, minor_units=left.minor_units + right.minor_units)
```

Semantic overload:

```sema
simulate operator +(book: Book, paper: Paper) -> Book !{model.invoke, model.embed} by editor:
    sem "Integrate the paper into the book at the correct conceptual locations"
    budget tokens=4096, time="12s"
    ensure result.title == book.title
    check semantics("all claims from paper are present in result with coherent context", paper, result, alpha=0.01)
    check semantics("result preserves the book's unrelated content", book, paper, result, alpha=0.01)
```

Removal is the same mechanism:

```sema
simulate operator -(book: Book, paper: Paper) -> Book !{model.invoke, model.embed} by editor:
    sem "Remove or redact the paper's claims from the book while preserving unrelated material"
    budget tokens=4096, time="12s"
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

Custom operator tokens are prototype-gated. Existing precedence classes are used
first (`+`, `-`, `*`, `/`, `%`, `&`, `|`, `^`, `<<`, `>>`). A future custom token form
is reserved:

```sema
operator infix "⊖" precedence additive (left: Book, right: Paper) -> Book:
    ...
```

The reserved form prevents ad-hoc parser drift while keeping room for domain
operators after grammar user testing.

## 5. Models

Models are pinned values. No model reference may float to provider defaults.

```sema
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

```sema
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

## 7. Bridge Declarations

`bridge` declares a typed membrane over existing foreign code. Normal native
files stay normal native files; Sema names only the exposed contract surface.

```sema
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

```sema
bridge python.isolated title_glue:
    expose def normalize_title(raw: str) -> str !{ffi.call}:
        sem "Normalize display whitespace in an isolated Python worker"
        ensure len(result) > 0
    begin python
        def normalize_title(raw):
            return " ".join(raw.split())
    end python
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

```sema
simulate def summarize(article: Article) -> Summary by writer:
    sem "Summarize for a professional dashboard"
    budget tokens=512, time="2s"
    ensure len(result.topics) >= 1
    check semantics("headline is supported by article body", article, result, alpha=0.01)
```

The implementation is not a prompt string. The compiler extracts a meaning IR
from names, types, descriptors, examples, and contracts.

## 9. Monitors

Monitors watch distribution assumptions behind statistical claims.

```sema
monitor summary_drift on summarize:
    capture result.embedding, result.topics
    baseline from assure
    test conformal_martingale(alpha=0.01)
    on drifted: alert("summary distribution drifted")
    on undecided: log.debug("insufficient evidence")
```

`baseline from assure` is a compiled prior. Production burn-in must arm the
runtime null before strong `degrade` or `heal` actions are honest.

Monitors compute statistics and yield three-valued verdicts; they are not the event
system. Typed domain signals with per-delivery handlers are `event`/`subscriber`
(§17 below; LANGUAGE.md §5.19), and a monitor may attach to an event stream
(`monitor X on SomeEvent:`) as a capture source.

## 10. Supervision And Healing

Healing is structural and patch-scoped.

```sema
supervise pipeline:
    restart limit=2, window="60s"
    fallback last_good_snapshot()
    heal budget=1, window="6h", scope=patch:
        require passes(pre_patch_assure)
        require passes(new_obligations)
        require replay(failing_trace)
        require monitors.conforming_after_burnin
        rollout shadow -> canary -> full
```

The healer has `code.patch` only for the blamed region and no endorsement power.

## 11. Interop

Use `native import` for mature ecosystem bindings and `ported def` for
toolchain-deterministic translation of self-contained algorithmic code.

```sema
native import python.isolated.pdf as pdf

ported def levenshtein(a: str, b: str) -> int from "vendor/lev.py":
    ensure result >= 0
    differential against source
```

Generated or untrusted foreign code must use isolated worker or component tiers.

## 12. Interpolation, Match, Regex, And SQL

Interpolated literals are typed templates with provenance, not plain string
concatenation.

```sema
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

```sema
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

```sema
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

```sema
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
- Placeholders type-check before rendering.
- Untrusted values cannot flow into `system` or `developer` roles unless they
  pass validation or an explicit policy grant.
- Rendering is deterministic unless the template body calls effectful code.

`context` declares a state machine over prompt slots:

```sema
context LibraryEditorContext:
    model library_editor
    state idle | integrating | redacting
    slot base role system = editor_system()
    transition idle -> integrating on integrate(book: Book, paper: Paper):
        replace slot task role user = integrate_task(book, paper)
        ensure tokens(self) <= 8192
    transition integrating -> redacting on redact(book: Book, paper: Paper):
        replace slot task role user = redact_task(book, paper)
        drop slot critique
```

Context rules:

- Slots have role, provenance, token budget, and retention policy.
- Only `replace`, `append`, and `drop` mutate slots.
- Transitions are typed by state and event.
- Retained context uses `memory.retain`; retrieval uses `memory.query`.
- Model calls consume `Prompt[T]` values through `use template ...`, or bind to a
  context instance's transition through `use context ...` (instance lifecycle per
  LANGUAGE.md §5.14 — container-scoped by default, explicit instances are values).
- A slot may declare `retention <expr>` and `budget ...` after its role.

## 14. Native Config And Injection

`args` declares the command-line surface as typed data:

```sema
args LedgerCli:
    config: Path = option("--config", default="config/ledger.yaml")
    tenant: str = option("--tenant")
    dry_run: bool = flag("--dry-run")
    overrides: list[ConfigPatch] = option("--set")
```

`config` merges declared sources into a typed tree. Every value keeps its source
provenance and must pass contracts before startup continues.

```sema
config LedgerConfig:
    source yaml LedgerCli.config
    source env prefix "FINOPS_"
    source cli LedgerCli.overrides
    tenant: str sem "Tenant id used for ledger reads and report routing"
    paths:
        inbound_dir: Path = "inbound/statements"
        ledger_snapshot: Path = "state/ledger/current.json"
    model:
        temperature: f32 = 0.1 where 0.0 <= value <= 2.0
        top_p: f32 = 0.9 where 0.0 < value <= 1.0
    require tenant == LedgerCli.tenant
```

`container`, `component`, `provide`, and `inject` declare the dependency graph:

```sema
component LedgerRuntime:
    lifetime scoped(run)
    inject:
        cfg: LedgerConfig
        writer: ModelClient named "anomaly_writer"
    def statement_files() -> list[Path] !{fs.read}:
        return list_files(cfg.paths.inbound_dir)

provide anomaly_writer(cfg: LedgerConfig) -> ModelClient lifetime singleton:
    return models.anomaly_writer.with(cfg.model)

container LedgerApp:
    args LedgerCli
    config LedgerConfig
    bind ModelClient named "anomaly_writer" = anomaly_writer(LedgerConfig)
    bind LedgerRuntime lifetime scoped(run)
    expose main

@LedgerApp
def main() -> None:
    runtime = inject LedgerRuntime
```

Injection rules:

- `inject` resolves by `(type, qualifier)` in the active container.
- Ambiguous or missing bindings are compile errors for static entrypoints.
- Lifetimes are `transient`, `scoped(name)`, or `singleton`.
- A singleton cannot capture scoped state unless it receives an explicit
  factory.
- Config values are immutable during a run unless the declaration opts into
  policy-visible `config.reload` or `config.watch`.

## 15. Tap Collectors

`collector` declares typed side-channel aggregation for plotting, experiment
tracking, tracing, and instrumentation.

```sema
collector ReconcileMetrics:
    candidate_score: f32 mode series retention ring(100_000)
    candidate: MatchCandidate mode bag retention ring(10_000)
    decision: ReconciliationDecision mode bag retention ring(50_000)
    export local path="out/metrics/reconciliation.arrow"
```

`|>` is the tap pipe. It records the left value and returns that same value:

```sema
score = candidate_score(bank, entry) |> ReconcileMetrics.candidate_score(
    bank_line_id=bank.id,
    ledger_entry_id=entry.id,
)
```

Tap rules:

- `left |> Collector.channel(args...)` has the same type and trust label as
  `left`.
- The channel type must accept the left value type.
- Taps add `observe.record`; exporters add `observe.export`.
- Hot-path recording is bounded and non-interfering by default.
- Collector modes are `series`, `histogram`, `stack`, `set`, `counts`, `bag`,
  and `last`.
- `|>` is reserved syntax, not user-overloadable operator sugar.

## 16. Native Parallelism

`parallel` is the explicit data-parallel form for collection transforms,
searches, reductions, and streams. `parallel [...]` is the compact comprehension
form when ordered parallel map is all that is needed.

```sema
worker ReconcileWorkers:
    lane best_effort
    workers auto
    batch min=32, max=512
    merge ordered
    on_error fail_fast

decisions = parallel lines map line => decide_match(line, ledger) by ReconcileWorkers
exact = parallel ledger find entry => exact_amount_match(bank, entry) ordered
total = parallel lines reduce Money.zero with (acc, line) => acc + line.amount ordered
events = parallel stream reports map report => extract_incident(report) unordered
scores = parallel [candidate_score(bank, entry) for entry in ledger]
```

Parallel rules:

- `=>` declares a typed lambda. Input types come from the iterable and output
  types come from the lambda body.
- Captures are immutable by default. Mutable shared state must be an explicit
  `Atomic[T]`, `Mutex[T]`, a collector tap, an event emission, or a declared
  reducer (there is no user-facing channel type in v0.1 — LANGUAGE.md Q12).
- `ordered` is the deterministic default for maps, filters, and reductions.
  `unordered` is legal for streams or proven associative/commutative reduces.
- Child tasks inherit policy, trust labels, collectors, container bindings, and
  cancellation from the parent scope.
- `worker` profiles tune lane, worker count, batch size, queue bounds, merge,
  budgets, and error behavior without changing program meaning.
- `on_error fail_fast` cancels siblings on first failure; `collect` returns
  typed result values; `skip` requires an optional output or monitor record.

## 17. Events

`event` declares a typed domain signal; `emit` publishes under the `event.emit`
effect; `subscriber` is the static registration counterpart to `monitor`.
Canonical semantics: LANGUAGE.md §5.19.

```sema
event IncidentQuarantined:
    sem "An ingested item was blocked by a semantic guard"
    incident: Incident
    evidence: SemanticsViolation
    key incident.region

def quarantine(i: Incident, v: SemanticsViolation) -> None !{event.emit, fs.write}:
    audit_store(i, v)
    emit IncidentQuarantined(incident=i, evidence=v)

subscriber quarantine_review on IncidentQuarantined:
    sem "Queue quarantined incidents for analyst review"
    where event.incident.severity >= Severity.high
    queue ring(4096), on_full=block
    handle event !{db.write}:
        review_queue.push(event.incident, event.evidence)
```

Event rules:

- Event fields carry `sem`/`where`/`coerce by` like struct fields; the payload is a
  boundary contract at the emit site, blame on the emitter.
- Subscribers are static declarations; the compiler sees the full delivery graph and
  warns on dead events and statically detectable emit cycles.
- `where` filters are effect-free; `handle` declares its own effect row and runs under
  the subscriber's policy, never the emitter's.
- Payload trust label = meet of field labels at emission; emitting endorses nothing.
- Queues are bounded; `on_full` is `block` (default), `drop_oldest`, or `fail`; drops
  are journaled, never silent.
- Delivery is journal-integrated, per-emitter FIFO per subscriber (per `key` when
  declared), exactly-once per subscriber within a run; handlers are structured
  children of the owning scope.
- Prelude lifecycle events (`Alert`, `MonitorVerdictChanged`, `HealEvent`,
  `ContainerStarted`, `PolicyDenied`) use this same construct.

## 18. Error Handling

No unwinding exceptions, no `raise`. Failures are typed `Error`-trait values in
`Result[T, E]` or sums; `expect`/`except` scrutinizes them; `?` propagates.
Canonical semantics: LANGUAGE.md §5.20.

```sema
def import_statement(path: Path) -> Result[Statement, IngestError] !{fs.read}:
    raw = fs.read_text(path)?
    stmt = parse_statement(raw)?
    return Ok(stmt)

expect rows = load_rows(path):
    reconcile(rows)
except ContractViolation as v:
    quarantine(path, evidence=v)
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

```sema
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

`with <expr> as x:` is the one scoped-binding construct — resources (`Scoped`
trait), `with policy(...)`, and scoped model rebinding are the same production.
Release is deterministic, reverse-order, journaled; there are no destructors.
Canonical semantics: LANGUAGE.md §5.21.

```sema
with db.connect(cfg.ledger_dsn) as conn:
    rows = conn.query(query)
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
- `simulate def ... -> T by m:` has decode built in; the optional
  `repair retries=..., patch=fields|full` clause tunes it.
- Repair ladder: R0 syntax → R1 shape (missing/unknown fields) → R2 types,
  `coerce by`, `where` refinements → R3 invariants plus calibrated
  `ensure semantics(...)`. Only the defects are fed back (minimal-diff field
  patch); the merged value re-runs the full ladder.
- Required on the wire = every non-`Option`, non-defaulted field; unknown
  fields are shape defects unless `extra=ignore`.
- Exhaustion (`retries`, enclosing `budget`, or an oscillating candidate) →
  typed `DecodeError` / `SimulationFailed` carrying the full repair transcript,
  plus the prelude event `RepairExhausted`.

```sema
struct Patient:
    sem "Structured patient record extracted from clinical notes"
    name: str sem "Patient legal name in Japanese script"
    age: int where 0 <= value <= 130 coerce by parse_age
    allergies: list[str]
    ward: Option[str]                       # optional on the wire

simulate def extract(note: str) -> Patient by extractor:
    sem "Extract structured patient data from the clinical note"
    repair retries=3, patch=fields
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

```sema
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

```sema
simulate def synthesize_scorer(spec: str) -> Code[(Candidate) -> f32 !{model.embed}]
        by coder:
    sem "Generate a Sema scoring function for the described ranking policy"

def rank(spec: str, candidates: list[Candidate])
        -> Result[list[f32], list[CompileDiag]]
        !{model.invoke, code.exec("scoring-sandbox"), model.embed}:
    scorer = compile(synthesize_scorer(spec))?
    return Ok(parallel candidates map c => scorer.run(c))
```

## 24. Services

`service` declares a typed remote interface — the fourth membrane (bridge =
in-process foreign code, `ported` = translated, `native import` = bound
library, `service` = separate process/machine). The wire ABI is §21's mapping:
arguments `serialize`, results `parse[T]` with the full repair ladder, blame
crosses the wire, responses endorse `untrusted → validated` by passing it.
Canonical semantics: LANGUAGE.md §5.24/D38.

```sema
service Ranker at endpoints.ranker:        # symbolic endpoint; URL in config/deploy
    sem "Candidate ranking; stateless, deterministic"
    def score(c: Candidate) -> f32
    def rank(cs: list[Candidate], k: int) -> Ranked
    budget deadline="250ms"

def shortlist(cs: list[Candidate]) -> Result[Ranked, ServiceError]
        !{net.connect("ranker")}:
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
  at-most-once. Wire defects vs a Sema peer → one defect-list round-trip;
  `repair` clauses are legal only for generative peers.
- Multi-turn exchanges: `use protocol <Name>` (session types, §5.12 lineage).

## 25. Streams And Pipelines

`Stream[T]` is the first-class type for data that must never be resident all at
once. The unit doctrine: the element type is the unit of *meaning*; the unit of
*transport* (framing, batching, chunking) is runtime-owned and invisible.
Canonical semantics: LANGUAGE.md §5.25/D39.

```sema
stream def rows(path: Path) -> Stream[Row] !{fs.read}:   # generator: lazy, pull-driven
    with open_csv(path) as f:
        while f.has_next():
            yield f.next_row()                           # suspends until pulled

def totals(path: Path) -> Money !{fs.read}:
    mut sum = Money.zero
    for batch in rows(path).batch(4096):                 # 100 GB file, O(batch) resident
        sum = sum + batch_total(batch)
    return sum

clean = follow(feed)                                     # pipeline: open, pipe, transform
    .filter(a => a.lang == "en", label="english")
    .distinct(within=10_000, label="dedupe")
    .map(normalize)
    .window(size=256, stride=256)

service Transcriber at endpoints.stt:
    def feed(a: Stream[Result[Window[AudioFrame], ServiceError]])
        -> Stream[Result[Segment, ServiceError]]
    budget deadline="30s"                                # bounds inter-element gaps
```

- Three producers, one type: `stream def` generators, `parallel stream` stages
  (§16), service streaming methods. One consumer protocol: `for` / adapters /
  downstream stages.
- Adapters (lazy, O(window)): `map`/`filter`/`flat_map`/`scan`/`take`/
  `take_while`/`distinct(within=)`/`batch(n)`/`window(size=, stride=, by=)`/
  `lift()`/`buffer(n)`/`collect()`. Grouping/sorting are bounded-scope: on
  `list` and inside windows/batches only — fix-it says "window first".
- Fallibility lives in the element type: `Stream[Result[T, E]]`. Terminator
  law: a broken stream yields exactly one terminal `Err`, never a silent stop.
  Wire rule: streams crossing `service` boundaries must carry
  `Result[U, E]` elements with `ServiceError` convertible into `E`.
- Stream values are affine scoped resources: consumed once, cancelled at scope
  exit, cancellation crosses the wire. Not `async` — no colored functions.
- `decode[Stream[U]]` = element-granular structured decode: each element runs
  the full §21 ladder as it completes; a failed element is an in-band `Err`.
- Bounded-memory law: O(queue + window) per stage regardless of stream length;
  `collect()` is the one explicit materialization point.

## 26. Debugging

Debugging is a view over the journal: post-mortem omniscient, deterministic
(model calls replay from the record), one snapshot format for humans and
models. Canonical semantics: LANGUAGE.md §5.26/D40.

```sema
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
  verification evidence, monitor baselines, and RLVR export.

## 27. Logging And Console

A log record is a typed prelude event on the events bus (§17): journaled,
replayable, interceptable, and routed purely by configuration. No new grammar —
`log.*`/`print` are prelude calls, `@log`/`@trace` use the existing decorator
production. Canonical semantics: LANGUAGE.md §5.27/D41.

```sema
def reconcile(lines: list[BankLine]) -> Report !{model.embed, observe.record}:
    log.info("reconcile started", count=len(lines))   # namespace = module, automatic
    log.debug(f"first line {lines[0].id}")            # rendering deferred to sinks
    print(f"processed {len(lines)} lines")            # print = console-routed level

@log(level=debug)          # entry/exit/duration/outcome; args/result as digests
def score(l: BankLine) -> f32 !{model.embed, observe.record}: ...

@trace                     # journal span; sema top + OTel exporter project it
def settle(batch: list[Report]) -> None !{db.write, observe.record}: ...

subscriber intercept on log.Record where level >= warn:   # interception = §17 events
    handle r !{event.emit}:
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

```sema
equation ridge_loss(w: Vec[f64], X: Matrix[f64], y: Vec[f64], lam: f64) -> f64:
    n := rows(X)                                   # := is definitional
    L(w) := (1/n) * Σ_{i ∈ 0..n} (⟨X[i], w⟩ - y[i])^2 + lam * ‖w‖_2^2
    return L(w)

equation fit(X: Matrix[f64], y: Vec[f64]) -> Approx[Vec[f64]]:
    return argmin_{w ∈ Reals(cols(X))} ridge_loss(w, X, y, 0.01) s.t. ‖w‖_1 ≤ 10.0

def step(w: Vec[f64], lr: f64) -> Vec[f64] !{}:   # row explicit: an `equation` callee is opaque to inference
    equation:                                      # inline form; bindings flow out
        g := ∇ridge_loss(w, data.X, data.y, 0.01)
    return w - lr * g

equation feasible(plan: list[Route], cap: f64) -> bool:
    return ∀ r ∈ plan : load(r) ≤ cap ∧ ∃ d ∈ r.drivers : certified(d)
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

## 29. Native Agents And Durable Circuits

`agent` and `circuit` are soft declaration keywords; they remain legal ordinary
identifiers outside a declaration head. An agent is function-shaped but requires
typed I/O and `by`; its effects are derived from the model and `use tools` list.
A circuit is function-shaped ordinary SEMA whose calls, `parallel`, `spawn`, values,
branches, and loops define a durable work graph.

```sema
agent researcher(brief: Brief) -> Evidence by models.researcher:
    sem "Collect attributable evidence"
    use tools [search, fetch]
    budget model_calls=8, tokens=12_000
    ensure len(result.sources) > 0

circuit synthesize(goal: Goal) -> Report !{model.invoke, agent.spawn}:
    budget agents=12, spawn_depth=2, model_calls=48, tokens=120_000
    evidence = parallel [researcher(question) for question in goal.questions]
    return (spawn writer(evidence)).join()?
```

`compile(source, under=envelope)` admits a generated agent only inside the
envelope. Its `.run(input)` site needs both `code.exec` and `agent.spawn`.

## 30. Grammar Excerpt

```ebnf
file            = { statement } ;
statement       = import_stmt | ported_import | native_import | def | ported_def
                | agent_decl | circuit_decl
                | operator_decl | bridge_decl | template_decl | context_decl
                | args_decl | config_decl | container_decl | component_decl | provide_decl
                | collector_decl | worker_decl | struct | enum_decl | trait_decl | impl_decl
                | model_decl | policy_decl | policy_attach | service_decl
                | monitor_decl | protocol_decl | supervise | event_decl | subscriber_decl
                | sem_decl | assure_decl | test_decl
                | match_stmt | with_stmt | expect_stmt | scope_block | yield_stmt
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
                  | "use" ( "template" | "context" | "protocol" ) call_expr NEWLINE
                  | "budget" kwargs NEWLINE | contract_clause } DEDENT ;
circuit_decl    = { decorator } [ "pub"? ] "circuit" IDENT [ type_params ]
                  "(" [ params ] ")" "->" type [ "!" effect_row ] ":" block ;
params          = param { "," param } ;
param           = [ "*" | "**" ] IDENT [ ":" type ] [ "=" expr ] ;   (* *args / **kwargs §5.29 *)
operator_decl   = { decorator } [ "simulate" ] "operator" operator_head
                  "(" [ params ] ")" [ "->" type ] [ "!" effect_row ]
                  [ "by" expr ] ":" block ;
operator_head   = operator_token
                | "infix" STRING "precedence" precedence_class ;
operator_token  = "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "<<"
                | ">>" | "==" | "~=" ;
precedence_class= "additive" | "multiplicative" | "comparison" | "logical" ;
block           = simple_stmt { ";" simple_stmt } NEWLINE          (* inline suite *)
                | NEWLINE INDENT { contract_clause | statement } DEDENT ;
contract_clause = ( "require" | "ensure" | "invariant" ) expr NEWLINE
                | "check" expr NEWLINE
                | "sem"? STRING NEWLINE
                | "budget" kwargs NEWLINE
                | "repair" kwargs NEWLINE               (* simulate def bodies only, §5.22 *)
                | "use" ( "template" call_expr | "context" call_expr
                        | "protocol" qualified_name ) NEWLINE ;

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

template_decl   = "template" IDENT "(" [ params ] ")" "->" prompt_type ":"
                  template_block ;
template_block  = NEWLINE INDENT { template_item | contract_clause | statement } DEDENT ;
template_item   = "role" role_name ":" template_block | "text" text_expr NEWLINE
                | "use" "template" call_expr NEWLINE ;
text_expr       = STRING | "f" STRING ;
role_name       = "system" | "developer" | "user" | "assistant" | "tool" | "data"
                | IDENT ;
prompt_type     = "Prompt" "[" type "]" ;

context_decl    = "context" IDENT ":" NEWLINE INDENT { context_item } DEDENT ;
context_item    = "model" expr NEWLINE
                | "state" IDENT { "|" IDENT } NEWLINE
                | "slot" IDENT "role" role_name [ "retention" expr ]
                  [ "budget" kwargs ] "=" expr NEWLINE
                | "transition" IDENT "->" IDENT "on" call_sig ":"
                  context_block ;
context_block   = NEWLINE INDENT { context_action | contract_clause | statement } DEDENT ;
context_action  = ( "replace" | "append" | "drop" ) "slot" IDENT
                  [ "role" role_name ] [ "=" expr ] NEWLINE ;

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
                | "bind" type [ "named" STRING ] [ "=" expr ] [ "lifetime" lifetime ] NEWLINE
                | "expose" IDENT NEWLINE ;
component_decl  = "component" IDENT ":" NEWLINE INDENT { component_item } DEDENT ;
component_item  = "lifetime" lifetime NEWLINE
                | "inject" ":" NEWLINE INDENT { inject_field } DEDENT
                | sem_decl | def ;
inject_field    = IDENT ":" type [ "named" STRING ] [ "=" expr ] NEWLINE ;
provide_decl    = "provide" IDENT "(" [ params ] ")" "->" type
                  [ "lifetime" lifetime ] ":" block ;
lifetime        = "transient" | "singleton" | "scoped" "(" IDENT ")" ;
inject_expr     = "inject" type [ "named" STRING ] ;

collector_decl  = "collector" IDENT ":" NEWLINE INDENT { collector_item } DEDENT ;
collector_item  = IDENT ":" type [ "mode" collector_mode ] [ "retention" expr ] NEWLINE
                | "export" qualified_name kwargs NEWLINE
                | "strict" NEWLINE ;
collector_mode  = "series" | "histogram" | "stack" | "set" | "counts" | "bag"
                | "last" ;
tap_expr        = expr "|>" collector_sink ;
collector_sink  = qualified_name [ "(" [ args ] ")" ] ;

worker_decl     = "worker" IDENT ":" NEWLINE INDENT { worker_item } DEDENT ;
worker_item     = "lane" IDENT NEWLINE
                | "workers" ( "auto" | expr ) NEWLINE
                | "batch" kwargs NEWLINE
                | queue_clause
                | "merge" parallel_merge NEWLINE
                | "on_error" parallel_error NEWLINE
                | "budget" kwargs NEWLINE ;
parallel_expr   = "parallel" expr parallel_op lambda_expr [ parallel_opts ]
                | "parallel" expr "reduce" expr "with" lambda_expr [ parallel_opts ]
                | "parallel" "stream" expr "map" lambda_expr [ parallel_opts ]
                | "parallel" list_comp ;
parallel_op     = "map" | "filter" | "find" | "any" | "all" ;
parallel_opts   = [ "by" expr ] [ parallel_merge ] [ "limit" expr ]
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
                | "budget" IDENT comparator expr NEWLINE
                | "justification" STRING NEWLINE ;
policy_single   = "allow" effect_list [ "except" except_list ] [ "where" expr ] NEWLINE
                | "forbid" [ "cap" ] effect_list [ "except" except_list ]
                  [ "where" expr ] NEWLINE ;
policy_group    = "allow" ":" NEWLINE INDENT
                  { effect_list [ "except" except_list ] [ "where" expr ] NEWLINE } DEDENT
                | "forbid" [ "cap" ] ":" NEWLINE INDENT
                  { effect_list [ "except" except_list ] [ "where" expr ] NEWLINE } DEDENT ;
effect_list     = effect { "," effect } ;
except_list     = ( effect | STRING ) { "," ( effect | STRING ) } ;
comparator      = "<=" | "<" | "==" ;
example_single  = "example" ( "allow" | "deny" ) ":" expr NEWLINE ;
example_group   = "examples" ":" NEWLINE INDENT { example_case } DEDENT ;
example_case    = ( "allow" | "deny" ) ":" NEWLINE INDENT { expr NEWLINE } DEDENT ;

monitor_decl    = "monitor"? IDENT "on" qualified_name ":" NEWLINE INDENT
                  "capture" expr_list NEWLINE
                  "baseline" ( "from" IDENT | STRING ) NEWLINE
                  "test" expr NEWLINE
                  { "on" IDENT ":" block } DEDENT ;

supervise       = "supervise"? IDENT ":" NEWLINE INDENT
                  [ "restart" kwargs NEWLINE ] [ "fallback" expr NEWLINE ]
                  [ "heal" kwargs ":" heal_block ] { statement } DEDENT ;
heal_block      = NEWLINE INDENT { "require" expr NEWLINE }
                  [ "rollout" IDENT { "->" IDENT } NEWLINE ] DEDENT ;

event_decl      = [ "pub"? ] "event"? IDENT ":" NEWLINE INDENT
                  { field_decl | sem_decl | contract_clause
                  | "key" qualified_name NEWLINE } DEDENT ;
emit_stmt       = "emit" qualified_name "(" [ args ] ")" NEWLINE ;
subscriber_decl = "subscriber"? IDENT "on" qualified_name ":" NEWLINE INDENT
                  [ "sem"? STRING NEWLINE ] [ "where" expr NEWLINE ]
                  [ queue_clause ]
                  "handle" IDENT [ "!" effect_row ] ":" block DEDENT ;
queue_clause    = "queue" expr [ "," "on_full" "=" IDENT ] NEWLINE ;

ported_def      = "ported"? "def" IDENT "(" [ params ] ")" [ "->" type ]
                  "from" STRING ":" ported_block ;
ported_block    = NEWLINE INDENT { contract_clause
                  | "differential" "against" IDENT NEWLINE } DEDENT ;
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
                  | "budget" kwargs NEWLINE
                  | "use" "protocol" qualified_name NEWLINE } DEDENT ;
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
