---
title: Policies
description: Native capability governance in Sema — policy blocks with allow/forbid/examples verified at load, @Policy decorators, and authority-shrinking scopes.
---

A `policy` is Sema's native governance construct: an analyzable, compile-checked
decision layer that **grants and confines the capabilities** code may exercise.
Where [effect rows](/governance/effects/) state what a function *wants* to do,
a policy states what the surrounding scope will *permit* — and it does so in the type
system, so denial is a compile error or a typed value, not a runtime surprise.

Policies key on **typed effects, never command strings.** Every string-matching gate
in a conventional harness ("block `rm -rf`", "deny URLs matching this regex") is
respellable and bypassable; a policy on `code.exec` or `net.connect("host")` is not.

## Why policies are in the language

In a typical LLM harness the safety rules — "never open a socket", "don't run
shell", "only this endpoint" — live in review comments, a linter, or a runtime
sandbox. They are outside the code's type, reimplemented per tool, and bypassable by
construction. Prompt injection is especially corrosive here: an untrusted model
output that reaches a shell is a breach, and the language cannot see it coming.

Sema makes the rules first-class. A policy is (a) an effect/capability restriction
checked by the type system — code under a policy **cannot reach a forbidden
capability by reachability**, including through closures (capture checking) — and (b)
a Cedar-shaped, total, non-Turing-complete, analyzable decision layer for runtime
grants (forbid overrides permit). Prompt injection stops being a breach and becomes
"a denied request with an audit trail."

## Syntax

A policy declares `allow:` and `forbid cap:` rules, embedded `examples:` that are
verified at load, and an optional `justification` quoted in every denial. That is
the whole vocabulary: a `deny` rule (write `forbid`), `where` predicates, policy
`budget` rules, and unknown words are `sema check` errors and refuse to load —
`deny:` exists only as the denied-example group inside `examples:`:

**Complete executable project — [`governance-policy-1`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture.

```sema
policy NoExecFromGen:
    allow:
        fs.read("data/**")
        net.connect("api.internal:443")
    forbid cap:
        code.exec, proc.spawn
        net.connect except "api.internal:443"
    examples:
        deny:
            code.exec("generated command")
        allow:
            net.connect("api.internal:443")
    justification "generated artifacts must never gain execution authority"

def main() -> None !{observe.record}:
    print("policy allow/deny examples admitted")
```

The block forms (`allow:` / `forbid cap:` / `examples:` on their own indented lines)
are the idiomatic spelling and what the corpus uses. They are pure sugar: `allow:`
followed by effect-list rows expands to one `allow` rule per row, `forbid cap:`
expands to `forbid cap ...` rules, and each `examples:` group expands to one
verified allowed/denied case per row (`examples:` is the only spelling; a single
`example allow:` line is rejected). Commas separate items inside one row; new rows keep
diagnostics local. The inline form (`allow eff, eff`) stays legal and is the
canonical AST the formatter prints.

## Attaching a policy: four points

A policy takes effect where it is *attached*. There are three code-level attachment
points plus the manifest root, `sema.toml [policy] root = "P"`, which attaches `P`
program-wide at load:

**Declaration (a decorator).** `@PolicyName` on a `def` or `simulate def` confines
that declaration:

**Non-runnable sketch.** Decorator/signature sketch, not runnable: Request, MigrationPlan, the writer model and the omitted simulate body are application declarations; ellipsis is not executable Sema.

```text
@NoExecFromGen
simulate def draft_migration(req: Request) -> MigrationPlan by models.writer: ...
```

**Block (`with policy(...)`).** A lexical scope confined for its dynamic extent:

**Non-runnable sketch.** Policy-scope sketch, not runnable: run_pipeline and inputs are application boundaries. Use a real pipeline under this policy; the policy never supplies the implementation.

```text
with policy(NoExecFromGen):
    run_pipeline(inputs)
```

**Module (`policy attach`).** `policy attach P` confines its own module: every call
of a callable defined there, and the module's top-level statements.

Module and decorator policies are pushed *before* parameter binding, so parameter
defaults and `@inject`ed values are evaluated under the callee's policies.

## Rules reference effect *instances*

Rules match parameterized effects, so a policy can be precise about endpoints and
paths rather than all-or-nothing:

**Non-runnable sketch.** Policy-body sketch, not runnable alone: these clauses belong inside one named policy declaration.

```text
allow:
    net.connect("api.internal:443")
    fs.read("data/**")
forbid cap:
    net.connect except "api.internal:443"
```

An `except` list takes instances of the row's effects; a bare string abbreviates an
instance of the row's single effect (`net.connect except "api.internal:443"`).
Effect instances are the only refinement: there are no `where` predicates and no
policy `budget` rules (spend caps live on callables and `with budget(...)` — see
[Budgets & Metering](/governance/budget/)).

## `examples:` are verified, not decorative

This is the property that makes a policy trustworthy. **At load, each direct-effect
example is checked against the policy itself:** an `allow:` example must be admitted
and a `deny:` example must be denied, or loading fails with a `policy example
claims …` error. A policy that claims to forbid `code.exec` but whose `deny:`
`code.exec(...)` example would actually be admitted *will not load*.

From the verified `finops-ledger` corpus (`policies.sema`):

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/finops-ledger/src/policies.sema`](https://github.com/Xpitfire/sema/blob/main/examples/finops-ledger/src/policies.sema#L29-L42); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
pub policy RegulatedExport:
    allow:
        fs.write("out/regulatory/**")
        net.connect("regulator-gateway.internal:443")
        model.invoke, model.embed
    forbid cap:
        code.exec, proc.spawn, package.install
    examples:
        allow:
            submit_report("https://regulator-gateway.internal:443/drafts")
        deny:
            submit_report("https://unknown.example/upload")
            code.exec(SuspiciousActivityDraft.summary)
    justification "Regulatory exports use one approved endpoint and cannot execute report content."
```

:::note
Function-call examples whose callee has not yet had its effects inferred — e.g.
`allow: write_book(...)` — are *skipped* pending effect inference on the callee, not
silently passed. Direct-effect examples (`code.exec(...)`, `fetch(...)`,
`db.read(sql"...")`) are the ones checked at load.
:::

## Composition: attachment only shrinks authority

Policies attach at four levels — manifest/package root, module, declaration, and
block — and **composition across all of them is lattice meet.** Nesting a scope, or
adding a decorator inside a module policy, can only *shrink* authority; it can never
widen it. This is what makes a policy prelude safe: an outer permissive default plus
an inner tight scope yields the tight scope's authority.

The `crisis-logistics` corpus uses several stacked policies for one service —
`CrisisService` for the pipeline, `PublicComms` for the publishing path, and
`ResponderMobile` for field devices — each forbidding `code.exec`/`proc.spawn` so no
untrusted report body can ever gain execution authority:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/crisis-logistics/src/policies.sema`](https://github.com/Xpitfire/sema/blob/main/examples/crisis-logistics/src/policies.sema#L29-L43); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
pub policy PublicComms:
    allow:
        fs.write("out/public/**")
        model.invoke, model.embed
        observe.record
        event.emit(IncidentQuarantined)
    forbid cap:
        net.connect except "public-alerts.internal:443"
        code.exec, proc.spawn
    examples:
        deny:
            publish(PublicBriefing.headline, destination="unknown-host:443")
        allow:
            publish(PublicBriefing.headline, destination="public-alerts.internal:443")
    justification "Public briefings can be published only through the approved alerting channel."
```

Note the `event.emit(IncidentQuarantined)` grant: a policy confines
[events](/governance/events/) per event type, just like network endpoints.

## Dynamic semantics: denials are typed values

Enforcement is live. `check_effects` denies a function whose declared
[effect row](/governance/effects/) is forbidden by an active policy, and
`net.connect` operations are checked against endpoint allow/forbid scopes at the
effect boundary. A denial is a **typed `Denied` value** carrying the policy name,
the rule, and the justification (quoted in the denial message) — catchable with
`except Denied`:

**Non-runnable sketch.** Application export sketch, not runnable: submit, confirm and draft require real domain implementations and endpoint configuration. The policy definition is shown above.

```text
with policy(RegulatedExport):
    expect result = submit(draft):
        confirm(result)
    except Denied as d:
        log.warn("export denied", policy=d.policy, why=d.justification)
```

Two further guarantees:

- **`proc.spawn` propagates the policy envelope into children** — a spawned process
  inherits the confinement, closing the "shell out and escape the sandbox" hole.
- **Code running under a policy cannot modify that policy.** `policy.change` is a
  distinguished, human-approved transaction; a healer or a `simulate` output can
  never widen its own authority.

## Failure modes

- **A function reaches a forbidden capability** → compile error by reachability
  (including through closures), or a typed `Denied` at the effect boundary.
- **An `examples:` claim is wrong** → the policy *fails to load* with `policy example
  claims …`; you cannot ship a policy that lies about its own effect.
- **An over-broad prelude** → approval fatigue. Mitigate with a standard policy
  prelude carrying per-capability defaults and tight inner scopes.
- **FFI opacity** → foreign code can hide effects; the kernel-sandbox backstop
  (Landlock/Seatbelt/Wasm) is the last line, documented in the governance spec.

## How it's checked

- `sema check <project>` verifies every policy's `examples:` at load and enforces
  effect-row denial against active policies.
- `sema assure <project> --grade silver` requires explicit rows, which makes policy
  reachability precise.
- Denials are journaled with policy, rule, and justification, so an injection attempt
  leaves an audit trail rather than a breach.

## See also

- [Effects & Capabilities](/governance/effects/) — the rows a policy confines.
- [Provenance & Trust](/governance/provenance/) — trust labels and the endorsement
  doors.
- [Supervise & Heal](/governance/supervise/) — how a healer runs under a
  patch-scoped envelope with zero endorsement power.
- [Construct Catalog](/reference/language-spec/05-construct-catalog/) — the full
  `policy` grammar.
