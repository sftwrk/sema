---
title: Reflection & Staged Code
description: Read a program's shape with reflect, admit generated source text as governed Code instead of eval, and turn errors into model-ready repair packets with trace.
---

AI-native programs need to reason about *themselves*: hand a model the exact shape
and meaning of a type, generate a new function at runtime, and turn a failure into
context a model can fix. Python does this with `getattr`/`setattr`/`eval` and a
stringly stack trace — unbounded, invisible to types, ungoverned. Sema does it
with three governed constructs: **`reflect`** (read-only introspection),
**`Code`** (admitted source as staged data), and **`trace`** (a first-class,
model-ready error packet).

This guide covers all three. They are the substrate the documentation generator
and the debugger share (see
[Documents & Reports](/guides/documents/#documentation-as-a-reflected-artifact)).

## `reflect` — read the program's shape

`reflect(T)` and `reflect(f)` return `TypeInfo` / `CallableInfo` values: fields
with their types and `sem` descriptors, contracts, effect rows, and the wire
schema — a runtime API over the same artifacts the compiler already sealed into
the binary. Reflection is **read-only** and pure (`!{}`): it reads compile-time
constants, and there is **no mutating reflection** — no `setattr`, no dynamic
member addition, no monkey-patching. A program cannot observe a different shape of
itself than the compiler proved.

The point is that reflection is **prompt-ready by construction**. `TypeInfo` and
`CallableInfo` carry a canonical, build-stable rendering, so handing a model the
shape *and meaning* of anything is one splice into a prompt template:

**Named real-context fragment — not standalone.** Compose with the complete [`guides-reflection-template`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json) source, configuration and inputs.

```sema
template extraction_prompt(note: str) -> Prompt[Patient]:
    role system:
        text "Extract a structured record. The target schema, with field meanings:"
        text f"{reflect(Patient)}"          # name, field types, sem descriptors, ranges
    role user:
        text f"{note}"
```

`simulate def` already does this implicitly — the meaning IR *is* reflected
context — and `reflect` hands the same artifact to your own templates and
`context` slots. Contracts and policy summaries reflect the same way, which is how
an agentic program can explain its own constraints to a model mid-flight.

:::tip
Reflecting a type into a prompt is more robust than describing its fields by hand:
change the struct and the prompt updates itself, because the description *is* the
reflected shape. See [Reflection is prompt-ready](/neurosymbolic/schemas/) in the
schema docs.
:::

## `Code` — admitted source as staged data

The implemented admission API consumes **Sema source text**: a generator returns
`str`, then `compile(source, sandbox="scoring-sandbox")?` admits that source as a
`Code` value. `compile` does not accept a generated `Code[T]` object or impose
a caller-supplied function-type parameter. The admitted function itself must
declare typed inputs/output and an explicit, non-wildcard effect row.

This complete example uses the canonical external-backend fixture. It requires a
real-model-enabled CLI plus admitted GGUF/tokenizer assets; no deterministic
provider replaces failed generation. The expected result is exactly `[4.0, 6.0]`:

**Complete executable project — [`language-generated-scorer`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture. Required: a real-model-enabled CLI and compatible GGUF/tokenizer assets installed at the manifest paths; generation is not mocked SEMA_DOCS_GGUF and SEMA_DOCS_TOKENIZER supply the admitted assets at the exact required_assets destinations. Missing assets are blocked, never deterministic fallback.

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

Three stages make this safe:

- **Admission.** `compile(source, sandbox="scoring-sandbox")` parses and
  type-checks the source, requires exactly one function or agent declaration,
  and validates its admission requirements. A function needs fully typed inputs
  and output plus an explicit effect row; wildcard rows are rejected. The result
  is a `Result` whose admitted `Code` is marked `validated`, never `trusted`.
  Omitting `sandbox` selects `staged-sandbox`, not `scoring-sandbox`. Agent-source
  admission instead requires its governed `under=AgentEnvelope(...)` context.
- **Execution.** `code.run(args)` checks `code.exec` authority for the admitted
  sandbox name and invokes the admitted declaration under its captured policies.
  The function's own declared effects and ordinary boundary contracts still
  apply. The example names `scoring-sandbox` both at admission and in the caller
  row; a governing root policy must permit that scope. A sandbox name is not
  authority granted by model-generated text.
- **Honest guarantees.** Source admission is not proof that a generated scoring
  algorithm implements its request. The fixture executes the admitted function
  on finite inputs and checks exact outputs; a rejection or wrong result remains
  a failure. `code.admitted` and `code.run` journal the admitted identity and
  execution sandbox, but those records alone do not certify behavior or replay.

:::caution[Prompt injection is contained by construction]
A prompt-injected candidate is born `untrusted`; admission lifts it to `validated`
at most, and with no sandbox grant it cannot execute. Injected text can be
*checked* but nothing it produces can *run* without the required authority. Running an admitted `Code` value never
modifies the program — staged code is data, not self-mutation.
:::

## `trace` — errors as repair packets

Debugging is first-class too. When an error is caught with `except` or reaches the
top level, the runtime captures it with its **call frames**; the `trace` keyword
then assembles a self-describing packet by reflecting the functions involved —
their signatures, effect rows, and docstrings — so a human *and* a model have
everything needed to self-fix behind one word:

**Complete executable project — [`guides-reflection-3`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture.

```sema
def connect(port: int) -> int !{}:
    require 1 <= port <= 65535
    return port

def main() -> None !{observe.record}:
    expect port = connect(0):
        print(port)
    except ContractViolation as e:
        packet = trace(e)
        ensure packet.kind == "ContractViolation"
        ensure len(packet.markdown) > 0
        print(packet.kind)
```

A `Trace` exposes `.kind`, `.message`, `.frames`, `.interfaces` (reflected
signatures), `.report` (human-readable), and `.markdown` (the LLM-ready repair
packet: the error and location, the call chain, the reflected interfaces with
their docstrings, any evidence values, and the repair task).

**An uncaught error prints the same packet automatically** — the stack trace a
user sees is already the context an agent needs, closing the self-repair loop.
This is the payoff of reflection: the doc reflector and the debugger share one
mechanism, so an error report carries the exact interfaces and intent, not just a
line number.

:::note
`trace` is deliberately a keyword, not a library call — as native as Python's
`traceback`, but reflected and model-ready by construction. The interactive
console surfaces it too: `sema repl` supports `:doc NAME` (a function's signature
+ docstring) and `:trace` (the last error's repair packet).
:::

## How they compose

The three constructs form a self-repair loop:

1. A function fails and raises a typed error.
2. `trace(e).markdown` reflects the involved interfaces into a repair packet.
3. A configured `simulate def … -> str` proposes complete Sema source text.
4. `compile(source, sandbox="scoring-sandbox")?` admits that text as `Code`;
   `.run` checks the corresponding execution authority and callable boundaries.
   Finite behavioral checks still decide whether the proposal meets its request.

Persistent adaptation stays the business of the governed paths — `heal` under its
gauntlet, descriptor-space regeneration at `simulate` sites — so dynamic staging
composes with them rather than bypassing them.

## Run and verify

Reflection is `!{}`. Staged execution journals its admission and execution,
but the generative scorer additionally needs the real backend assets declared
in its canonical fixture. Check and run the configured project, then evaluate
its explicit behavioral assertions:

**Foreign/configuration example — not standalone Sema.** Shell command example, not standalone Sema; substitute project/run identifiers and satisfy the stated prerequisites before running.

```bash
sema check <your-project>
SEMA_STRICT=1 sema run <your-project>
sema assure <your-project> --grade silver
```

Treat an admitted `Code.run` site as a dynamic boundary: source admission and a
journal are not behavioral proof. Qualify its configured backend, authority and
explicit finite assertions rather than declaring it proved from run history.

## Variations

- **Schema-in-prompt.** Splice `reflect(T)` into any `simulate def` prompt so the
  model always sees the target shape and meaning — see
  [Schemas & Typed Decode](/neurosymbolic/schemas/).
- **Explain your constraints.** `reflect` a contract-bearing function to show a
  model the rules it must respect before it proposes a change.
- **Mid-flight self-heal.** Obtain `trace(e).markdown` *without* an uncaught error
  and feed it to a repair `simulate` — the program fixes itself before aborting.

## See also

- [Schemas & Typed Decode](/neurosymbolic/schemas/) · [simulate & Models](/neurosymbolic/simulate/)
- [Contracts](/neurosymbolic/contracts/) · [Supervise & Heal](/governance/supervise/)
- [Documents & Reports](/guides/documents/)
