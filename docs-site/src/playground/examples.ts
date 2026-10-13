export const PLAYGROUND_EXAMPLES = [
  {
    id: 'hello',
    group: 'Language core',
    title: 'Hello, Cortex SEMA',
    concepts: 'def · explicit type · pure !{} · observe.record',
    summary: 'A pure function: !{} proves greeting has no model, network, filesystem, or process effects. Printing is observable, so main declares observe.record.',
    source: `def greeting(name: str) -> str !{}:
    return "hello from " + name

def main() -> str !{observe.record}:
    message = greeting("Cortex SEMA")
    print(message)
    return message`,
  },
  {
    id: 'fibonacci',
    group: 'Language core',
    title: 'Typed recursion',
    concepts: 'types · recursion · deterministic !{}',
    summary: 'Python-shaped syntax with explicit types: fibonacci is deterministic !{}, and main declares observe.record because printing is observable.',
    source: `def fibonacci(n: int) -> int !{}:
    if n < 2:
        return n
    return fibonacci(n - 1) + fibonacci(n - 2)

def main() -> int !{observe.record}:
    answer = fibonacci(10)
    ensure answer == 55
    print("fib(10) = " + str(answer))
    return answer`,
  },
  {
    id: 'strings-templates',
    group: 'Language core',
    title: 'Strings & templates',
    concepts: 'quotes · escapes · r/rf raw · format specs · re typed capture',
    summary: 'Quotes are interchangeable, escapes are strict, raw r/rf strings keep backslashes literal while {expr} stays live, and f-strings take format specs.',
    source: `def classify(memo: str) -> str !{}:
    match memo:
        case re"^REF (?P<num:int>\\d+)$":
            return "ref=" + str(num)
        case _:
            return "unclassified"

def main() -> str !{observe.record}:
    single = 'single quotes'
    double = "double quotes"
    accent = "caf\\u00e9 with a\\nnewline escape"
    pattern = r'\\d+'
    price = 1234.5
    aligned = f"price={price:>8.2f}"
    braces = f"{{literal}} braces around {double}"
    raw_template = rf"raw template: {pattern} interpolates, \\d stays literal"
    rendered = "\\n".join([single, accent, aligned, braces, raw_template, classify("REF 8842")])
    print(rendered)
    return rendered`,
  },
  {
    id: 'regex-match',
    group: 'Language core',
    title: 'Typed regex extraction',
    concepts: 'match · re literal · named typed captures',
    summary: 'Regex literals are raw—\\d needs no double escaping—and named captures decode directly into typed local bindings.',
    source: `def classify_memo(raw: str) -> str !{}:
    match raw:
        case re"^FEE (?P<amount:int>\\d+) (?P<currency>[A-Z]{3})$":
            return "fee=" + str(amount) + " currency=" + currency
        case re"^REF (?P<num:int>\\d+)$":
            return "ref=" + str(num)
        case re"^PAYMENT (?P<reference>[A-Z0-9-]+)$":
            return "payment=" + reference
        case _:
            return "unclassified"

def main() -> str !{observe.record}:
    classification = classify_memo("FEE 250 EUR") + " | " + classify_memo("REF 8842")
    print(classification)
    return classification`,
  },
  {
    id: 'structured-data',
    group: 'Language core',
    title: 'Semantic structured data',
    concepts: 'struct · sem · enum · invariant · match',
    summary: 'Semantic field meaning, structural invariants, enums, and exhaustive routing live together in the language instead of an SDK schema.',
    source: `enum Priority:
    low
    medium
    critical

struct Incident:
    sem "A validated operational incident ready for deterministic routing"
    title: str sem "Short operator-facing description"
    priority: Priority
    invariant len(title) > 0

def route(incident: Incident) -> str !{}:
    match incident.priority:
        case Priority.critical:
            return "page on-call now"
        case Priority.medium:
            return "queue for this shift"
        case _:
            return "record for review"

def main() -> str !{observe.record}:
    incident = Incident(
        title="payment gateway unavailable",
        priority=Priority.critical,
    )
    action = route(incident)
    print(action)
    return action`,
  },
  {
    id: 'operators',
    group: 'Language core',
    title: 'Contract-gated operator',
    concepts: 'operator + · struct · require',
    summary: 'Domain operators remain typed and effect-checked; this Money addition refuses cross-currency inputs at the contract boundary.',
    source: `struct Money:
    currency: str
    minor_units: int

operator +(left: Money, right: Money) -> Money !{}:
    require left.currency == right.currency
    return Money(
        currency=left.currency,
        minor_units=left.minor_units + right.minor_units,
    )

def main() -> str !{observe.record}:
    subtotal = Money(currency="EUR", minor_units=1299)
    shipping = Money(currency="EUR", minor_units=450)
    total = subtotal + shipping
    receipt = total.currency + " " + str(total.minor_units)
    print(receipt)
    return receipt`,
  },
  {
    id: 'semantic-dedup',
    group: 'Neurosymbolic & agents',
    title: 'Semantic cluster & de-dup',
    concepts: 'semantic.cluster · semantic.dedup · model.embed',
    summary: 'Native semantic verbs use the deterministic local embedding seam here; a production embedder plugs into the same typed effect path.',
    source: `def main() -> str !{model.embed, observe.record}:
    items = ["cat", "cat", "dog", "cat", "dog"]
    deduped = semantic.dedup(items, 0.99)
    groups = semantic.cluster(items, 0.99)
    report = f"unique={deduped}\\ngroups={len(groups)}\\nfirst_group_size={len(groups[0])}"
    print(report)
    return report`,
  },
  {
    id: 'agent-loop',
    group: 'Neurosymbolic & agents',
    title: 'Bounded belief-driven loop',
    concepts: 'loop_until · Belief · typed state',
    summary: 'A bounded agent loop accumulates evidence in the Sema standard-library Belief type and stops at a confidence threshold.',
    source: `from std.agent_loop import loop_until
from std.belief import Belief

struct ResearchState:
    iteration: int
    facts: int
    belief: Belief

def main() -> str !{observe.record}:
    evidence = [0.7, 0.8, 0.9, 0.95]
    facts_per_step = [3, 2, 4, 1]
    step = lambda state: ResearchState(
        iteration=state.iteration + 1,
        facts=state.facts + facts_per_step[state.iteration],
        belief=state.belief.bumped(evidence[state.iteration]),
    )
    done = lambda state: state.belief.confidence() >= 0.68
    start = ResearchState(
        iteration=0,
        facts=0,
        belief=Belief(alpha=1.0, beta=1.0, history=[0.5]),
    )
    finished = loop_until(start, len(evidence), step, done)
    summary = f"stopped={finished.iteration} facts={finished.facts} confidence={finished.belief.confidence()}"
    print(summary)
    return summary`,
  },
  {
    id: 'contracts',
    group: 'Governance & verification',
    title: 'Checked financial contract',
    concepts: 'require · ensure · invariant',
    summary: 'Invariants protect constructed values, require checks the caller boundary, and ensure validates the returned result.',
    source: `struct Invoice:
    total_minor: int
    paid_minor: int
    invariant total_minor >= 0
    invariant paid_minor >= 0

def outstanding(invoice: Invoice) -> int !{}:
    require invoice.paid_minor <= invoice.total_minor
    ensure result >= 0
    return invoice.total_minor - invoice.paid_minor

def main() -> int !{observe.record}:
    invoice = Invoice(total_minor=12500, paid_minor=8200)
    remaining = outstanding(invoice)
    print("outstanding_minor=" + str(remaining))
    return remaining`,
  },
  {
    id: 'meter',
    group: 'Governance & verification',
    title: 'Usage meter & hard cap',
    concepts: 'with meter · with budget · BudgetExceeded',
    summary: 'Model usage is ambient and inspectable; the second call inside a one-call budget is blocked as a typed error.',
    source: `def over_budget() -> None !{model.invoke}:
    with budget(model_calls=1) as cap:
        generate("first", 8)
        generate("second", 8)

def main() -> str !{model.invoke, observe.record}:
    mut calls = 0
    mut prompt_tokens = 0
    with meter as usage:
        generate("alpha beta gamma", 12)
        generate("one two", 12)
        calls = usage.total_calls
        prompt_tokens = usage.prompt_tokens

    mut blocked = false
    expect over_budget():
        blocked = false
    except BudgetExceeded as error:
        blocked = true

    report = f"calls={calls} prompt_tokens={prompt_tokens} budget_blocked={blocked}"
    ensure calls == 2
    ensure prompt_tokens == 6
    ensure blocked
    print(report)
    return report`,
  },
  {
    id: 'budget',
    group: 'Governance & verification',
    title: 'Catch a budget violation',
    concepts: 'budget · expect/except · typed error',
    summary: 'Budgets are runtime-enforced scopes, and violations arrive as an explicit BudgetExceeded value rather than hidden billing state.',
    source: `def spend() -> None !{model.invoke}:
    with budget(model_calls=1) as cap:
        generate("first call", 8)
        generate("second call", 8)

def main() -> str !{model.invoke, observe.record}:
    mut message = "budget was not enforced"
    expect spend():
        message = "budget was not enforced"
    except BudgetExceeded as error:
        message = "BudgetExceeded: second model call blocked"
    ensure message == "BudgetExceeded: second model call blocked"
    print(message)
    return message`,
  },
  {
    id: 'simulate',
    group: 'Featured capabilities',
    title: 'Model-backed incident summary',
    concepts: 'model · simulate def · sem · budget · contracts',
    summary: 'The real simulate/generation contract pipeline runs against the explicitly opted-in deterministic test engine—not real-model quality evidence. `by` names a declared model; the budget time is a duration literal.',
    source: `model playground_model = model("playground-model")

simulate def summarize(note: str) -> str !{model.invoke} by playground_model:
    sem "Return one concise operator summary grounded only in the supplied note"
    budget tokens=128, time=1s
    ensure len(result) > 0
    check semantics("summary is concise and supported by the note", note, result)

def main() -> str !{model.invoke, observe.record}:
    summary = summarize("Gateway latency rose after deploy 42; rollback restored service.")
    print(summary)
    return summary`,
  },
  {
    id: 'policy',
    group: 'Featured capabilities',
    title: 'Policy-confined local model',
    concepts: 'policy · allow · forbid · justification',
    summary: 'Program policy narrows the sealed Cortex posture: local model work and console output are allowed while network, writes, and execution stay forbidden.',
    source: `policy LocalAnalyst:
    allow:
        model.invoke, model.embed, observe.record
    forbid cap:
        fs.write, net.connect, code.exec, proc.spawn
    examples:
        allow:
            generate("summarize locally", 12)
        deny:
            fetch("https://example.com")
    justification "Analysis stays inside the governed local model boundary."

@LocalAnalyst
def main() -> str !{model.invoke, observe.record}:
    completion = generate("Return a short local-only incident summary", 16)
    print(completion)
    return completion`,
  },
] as const;
