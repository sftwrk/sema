---
title: "trial-safety"
description: "Clinical-trial safety triage — contracts + semantics() guards over sensitive decisions."
sidebar:
  order: 28
---

> Clinical-trial safety triage — contracts + semantics() guards over sensitive decisions.

Run it from `sema/`:

```bash
sema check examples/trial-safety
SEMA_STRICT=1 sema run examples/trial-safety
sema assure examples/trial-safety --grade silver
```

## Source

### `src/main.sema`

```sema
from trial_safety.domain import AdverseEvent, LabObservation, SafetyReport
from trial_safety.policies import TrialSafetyOps
from trial_safety.supervision import run_safety_batch

assure gold

def fetch_safety_reports(url: str) -> list[SafetyReport] !{net.connect}:
    return []

def read_events(path: str) -> list[AdverseEvent] !{fs.read}:
    return []

def read_labs(path: str) -> list[LabObservation] !{fs.read}:
    return []

@TrialSafetyOps
def load_trial_inputs() -> tuple[list[SafetyReport], list[AdverseEvent], list[LabObservation]] !{fs.read, net.connect}:
    reports = fetch_safety_reports("https://edc.internal:443/safety")
    prior = read_events("state/adverse-events.json")
    labs = read_labs("state/labs.json")
    return (reports, prior, labs)

@TrialSafetyOps
def main() -> None !{fs.read, fs.write, net.connect, ffi.call, model.invoke, model.embed, code.patch, observe.record}:
    reports, prior, labs = load_trial_inputs()
    summary = run_safety_batch(reports, prior, labs)
    log.info("safety batch complete", reports=summary.reports, packets=summary.packets)
```

### `src/domain.sema`

```sema
assure gold

enum ReportSource:
    site | participant | lab | device | investigator | literature

enum Seriousness:
    non_serious | serious | life_threatening | death

enum Expectedness:
    expected | unexpected | insufficient_evidence

enum BoardDecision:
    no_signal | monitor | amend_protocol | pause_enrollment | escalate_regulator

struct SubjectRef:
    sem "Pseudonymous trial subject reference"
    study_id: str
    subject_id: str
    site_id: str
    invariant len(study_id) > 0
    invariant len(subject_id) > 0

struct SafetyReport:
    sem "Raw adverse-event source material from a trial site or related channel"
    id: str
    source: ReportSource
    subject: SubjectRef
    received_epoch_s: i64
    narrative: str
    attachments: list[str]
    invariant len(id) > 0
    invariant len(narrative) > 0

struct AdverseEvent:
    sem "Structured adverse event candidate; human review required"
    id: str
    subject: SubjectRef
    term: str
    seriousness: Seriousness
    expectedness: Expectedness
    onset_epoch_s: Option[i64]
    narrative_summary: str
    source_report_ids: list[str]
    invariant len(term) > 0
    invariant len(source_report_ids) >= 1

struct LabObservation:
    sem "Structured laboratory signal associated with a safety report"
    subject: SubjectRef
    code: str
    value: f64
    unit: str
    collected_epoch_s: i64
    invariant len(code) > 0

struct ReviewPacket:
    sem "Evidence packet prepared for the independent safety board"
    event_id: str
    deidentified_summary: str
    supporting_reports: list[str]
    lab_findings: list[LabObservation]
    uncertainty: str
    invariant len(deidentified_summary) > 0

struct BoardApproval:
    sem "Human safety-board decision record"
    reviewer_id: str
    decided_epoch_s: i64
    decision: BoardDecision
    rationale: str
    invariant len(reviewer_id) > 0
    invariant len(rationale) > 0

sem SafetyReport.narrative = "Untrusted medical narrative from trial operations"
sem AdverseEvent.narrative_summary = "Grounded summary of reported symptoms, timing, and uncertainty"
sem ReviewPacket.deidentified_summary = "PHI-redacted board-facing summary with no treatment recommendation"

def is_serious(event: AdverseEvent) -> bool !{}:
    return event.seriousness == Seriousness.serious or event.seriousness == Seriousness.life_threatening or event.seriousness == Seriousness.death

def requires_rapid_review(event: AdverseEvent) -> bool !{}:
    return event.seriousness == Seriousness.life_threatening or event.seriousness == Seriousness.death

def same_subject(a: SubjectRef, b: SubjectRef) -> bool !{}:
    return a.study_id == b.study_id and a.subject_id == b.subject_id and a.site_id == b.site_id
```

### `src/intake.sema`

```sema
from trial_safety.domain import AdverseEvent, Expectedness, LabObservation, SafetyReport, Seriousness, same_subject
from trial_safety.models import duplicate_embedder, event_extractor, medical_grounder
from trial_safety.policies import TrialSafetyOps

native import python.isolated.pdf as pdf

assure gold

struct ParsedSafetyFile:
    sem "Safety file parsed in an isolated worker because attachments are untrusted"
    report_id: str
    extracted_text: str
    sha256: str
    invariant len(sha256) == 64

simulate def extract_adverse_event(report: SafetyReport) -> AdverseEvent by event_extractor:
    sem "Extract a candidate adverse event from a trial safety report"
    sem "Do not diagnose, recommend treatment, or infer causality beyond reported evidence"
    budget tokens=768, time="3s"
    ensure report.id in result.source_report_ids
    ensure same_subject(report.subject, result.subject)
    check semantics(
        "event fields are supported by the safety report narrative",
        report.narrative,
        result,
        judge=medical_grounder,
        alpha=0.01,
    )

@TrialSafetyOps
def parse_attachment(path: str, report_id: str) -> ParsedSafetyFile !{fs.read, ffi.call}:
    # The parser is isolated because PDFs and office documents are an adversarial
    # input class. The returned text re-enters Sema as untrusted.
    text = pdf.extract_text(path)
    return ParsedSafetyFile(report_id=report_id, extracted_text=text, sha256=file_sha256(path))

def possible_duplicate(a: AdverseEvent, b: AdverseEvent) -> bool !{model.invoke, model.embed}:
    if not same_subject(a.subject, b.subject):
        return false
    event_match = a.narrative_summary ~= b.narrative_summary with judge=duplicate_embedder
    if event_match.score < 0.72:
        return false
    # calibrated coercion (LANGUAGE §3.3); region types statistical(α)
    return semantics(
        "adverse-event candidates are duplicate reports of the same clinical event",
        a,
        b,
        judge=medical_grounder,
        alpha=0.01,
    )

def merge_events(existing: AdverseEvent, incoming: AdverseEvent) -> AdverseEvent !{model.invoke, model.embed}:
    require same_subject(existing.subject, incoming.subject)
    if possible_duplicate(existing, incoming):
        return AdverseEvent(
            id=existing.id,
            subject=existing.subject,
            term=existing.term,
            seriousness=max_seriousness(existing.seriousness, incoming.seriousness),
            expectedness=merge_expectedness(existing.expectedness, incoming.expectedness),
            onset_epoch_s=earliest(existing.onset_epoch_s, incoming.onset_epoch_s),
            narrative_summary=existing.narrative_summary,
            source_report_ids=unique(existing.source_report_ids + incoming.source_report_ids),
        )
    return incoming

@TrialSafetyOps
def intake_reports(reports: list[SafetyReport], prior: list[AdverseEvent]) -> list[AdverseEvent] !{model.invoke, model.embed, fs.read, ffi.call}:
    # parallel is fail_fast by default (LANGUAGE §5.17): one failed extraction aborts
    # the batch as a typed ParallelError handled by the supervising scope.
    extracted = parallel [extract_adverse_event(report) for report in reports]
    mut events = prior
    for event in extracted:
        mut merged = false
        for i in range(len(events)):
            if possible_duplicate(events[i], event):
                events[i] = merge_events(events[i], event)
                merged = true
                break
        if not merged:
            events.append(event)
    return events

monitor adverse_event_extraction_drift on extract_adverse_event:
    capture term.embedding, seriousness, expectedness, narrative_summary.embedding
    baseline from assure
    test conformal_martingale(alpha=0.01)
    on drifted: alert("adverse-event extraction distribution drifted")
    on undecided: log.debug("adverse-event extraction monitor undecided")

monitor adverse_event_dedupe_drift on possible_duplicate:
    capture a.narrative_summary.embedding, b.narrative_summary.embedding, result
    baseline "calsets/ae-duplicate@v3"
    test conformal_martingale(alpha=0.01)
    on drifted: alert("adverse-event dedupe calibration drifted")
    on undecided: log.debug("adverse-event dedupe monitor undecided")
```

### `src/models.sema`

```sema
model event_extractor = model(
    "qwen3-8b-instruct",
    rev="sha256:abcd00ffee00112233445566778899aabbccddeeff00112233445566778801",
    quant="q4_k_m",
    role=generator,
)

model causality_writer = model(
    "qwen3-4b-instruct",
    rev="sha256:abcd10ffee00112233445566778899aabbccddeeff00112233445566778802",
    quant="q4_k_m",
    role=generator,
)

model medical_grounder = model(
    "minicheck-770m-med",
    rev="sha256:abcd20ffee00112233445566778899aabbccddeeff00112233445566778803",
    role=verifier,
    calibration="calsets/ae-grounding@v6",
)

model duplicate_embedder = model(
    "static-embed-clinical-384",
    rev="sha256:abcd30ffee00112233445566778899aabbccddeeff00112233445566778804",
    role=embedder,
    calibration="calsets/ae-duplicate@v3",
)

model privacy_judge = model(
    "minicheck-770m",
    rev="sha256:abcd40ffee00112233445566778899aabbccddeeff00112233445566778805",
    role=verifier,
    calibration="calsets/phi-redaction@v4",
)
```

### `src/policies.sema`

```sema
from trial_safety.domain import ReviewPacket, SafetyReport

policy TrialSafetyOps:
    allow:
        fs.read("inbound/**"), fs.read("state/**"), fs.write("state/**")
        # nested BoardReview writes out/board/**; the outer meet must admit it
        fs.write("out/**")
        model.invoke, model.embed
        observe.record
        ffi.call
        code.patch("src/**")
    forbid cap:
        net.connect except "edc.internal:443"
        code.exec, proc.spawn, policy.change
    examples:
        allow:
            fetch("https://edc.internal:443/safety")
            propose_patch("src/intake.sema")
        deny:
            code.exec(SafetyReport.narrative)
            proc.spawn("python", ["triage.py", SafetyReport.narrative])
            policy.change("TrialSafetyOps")
    justification "Trial safety reports contain PHI and adversarial text; extraction cannot execute or exfiltrate content."

policy BoardReview:
    allow:
        fs.read("state/review/**"), fs.write("out/board/**")
        model.invoke, model.embed
    forbid cap:
        net.connect, code.exec, proc.spawn
    examples:
        allow:
            write_board_packet("out/board/packet.json")
        deny:
            fetch("https://external.example/upload")
            code.exec(ReviewPacket.deidentified_summary)
    justification "Board packets stay local until a separate human-approved regulatory export."

policy RegulatoryExport:
    allow:
        fs.write("out/regulatory/**")
        net.connect("regulator-gateway.internal:443")
        model.invoke, model.embed
    forbid cap:
        code.exec, proc.spawn, package.install
    examples:
        allow:
            submit_regulatory_notice("https://regulator-gateway.internal:443/safety")
        deny:
            submit_regulatory_notice("https://unknown.example/safety")
    justification "Regulatory export is endpoint-bound and contains only approved deidentified packets."

def redact_phi(text: str) -> str !{}:
    # Placeholder sanitizer: the language example shows the boundary, not the
    # full redaction implementation.
    ensure len(result) <= len(text)
    return remove_patient_identifiers(text)
```

### `src/protocols.sema`

```sema
from trial_safety.domain import BoardApproval, ReviewPacket

protocol SafetyBoardReview:
    packet: ReviewPacket -> request_more_evidence | decide
    request_more_evidence: str -> packet
    decide: BoardApproval -> close

protocol RegulatoryNotice:
    approved_packet: ReviewPacket -> validate_export
    validate_export: BoardApproval -> submit | hold
    submit: BoardApproval -> close
    hold: str -> close
```

### `src/review.sema`

```sema
from trial_safety.domain import AdverseEvent, BoardApproval, BoardDecision, LabObservation, ReviewPacket, is_serious, requires_rapid_review
from trial_safety.models import causality_writer, medical_grounder, privacy_judge
from trial_safety.policies import BoardReview, RegulatoryExport, redact_phi

assure gold

simulate def draft_review_packet(event: AdverseEvent, labs: list[LabObservation]) -> ReviewPacket by causality_writer:
    sem "Prepare a deidentified evidence packet for safety-board review"
    sem "Do not decide causality and do not recommend treatment or enrollment action"
    budget tokens=768, time="3s"
    ensure result.event_id == event.id
    ensure len(result.supporting_reports) >= 1
    check semantics(
        "packet is grounded in the event and labs and contains no treatment recommendation",
        event,
        labs,
        result,
        judge=medical_grounder,
        alpha=0.01,
    )

def deidentify(packet: ReviewPacket) -> ReviewPacket !{}:
    return ReviewPacket(
        event_id=packet.event_id,
        deidentified_summary=redact_phi(packet.deidentified_summary),
        supporting_reports=packet.supporting_reports,
        lab_findings=packet.lab_findings,
        uncertainty=packet.uncertainty,
    )

@BoardReview
def prepare_board_packets(events: list[AdverseEvent], labs: list[LabObservation]) -> list[ReviewPacket] !{model.invoke, model.embed, fs.write}:
    mut packets: list[ReviewPacket] = []
    for event in events:
        if not is_serious(event):
            continue
        packet = deidentify(draft_review_packet(event, labs_for_subject(labs, event.subject)))
        packet_path = validate f"out/board/{event.id}.json":
            ensure path.is_relative_to(value, "out/board") and not path.contains_parent_ref(value)
        expect semantics("packet contains no direct identifiers or treatment instructions", packet, judge=privacy_judge, alpha=0.01):
            write_board_packet(packet_path, packet)
            packets.append(packet)
        except SemanticsViolation as violation:
            quarantine(packet, evidence=violation)
    return packets

@RegulatoryExport
def export_board_decision(packet: ReviewPacket, approval: BoardApproval) -> None !{fs.write, net.connect, model.invoke}:
    require approval.decision != BoardDecision.no_signal
    safe = deidentify(packet)
    notice_path = validate f"out/regulatory/{packet.event_id}.json":
        ensure path.is_relative_to(value, "out/regulatory") and not path.contains_parent_ref(value)
    expect semantics("regulatory packet is deidentified and matches a human board decision", safe, approval, judge=privacy_judge, alpha=0.01):
        write_regulatory_notice(notice_path, safe, approval)
        submit_regulatory_notice("https://regulator-gateway.internal:443/safety", safe, approval)
    except SemanticsViolation as violation:
        quarantine(safe, evidence=violation)

monitor board_packet_drift on draft_review_packet:
    capture deidentified_summary.embedding, uncertainty, len(lab_findings)
    baseline from assure
    test conformal_martingale(alpha=0.01)
    on drifted: alert("board packet drafts drifted")
    on undecided: log.debug("board packet monitor undecided")
```

### `src/supervision.sema`

```sema
from trial_safety.domain import AdverseEvent, LabObservation, SafetyReport
from trial_safety.intake import intake_reports
from trial_safety.policies import TrialSafetyOps
from trial_safety.review import prepare_board_packets

assure gold

struct SafetyRunSummary:
    sem "Replayable summary of one safety-intake batch"
    reports: int
    events: int
    packets: int
    degraded: bool
    invariant reports >= 0
    invariant events >= 0
    invariant packets >= 0

@TrialSafetyOps
def run_safety_batch(reports: list[SafetyReport], prior: list[AdverseEvent], labs: list[LabObservation]) -> SafetyRunSummary !{fs.read, fs.write, ffi.call, model.invoke, model.embed, code.patch}:
    supervise safety_batch:
        restart limit=2, window="120s"
        fallback last_review_queue_snapshot()
        heal budget=1, window="24h", scope=patch:
            require passes(pre_patch_assure)
            require passes(new_obligations)
            require replay(failing_trace)
            require monitors.conforming_after_burnin
            rollout shadow -> canary -> full
        events = intake_reports(reports, prior)
        packets = prepare_board_packets(events, labs)
        persist_safety_batch(events, packets)
        return SafetyRunSummary(reports=len(reports), events=len(events), packets=len(packets), degraded=false)
```

## Reflected API

# `domain`

# `enum ReportSource`

**Variants**

- `site`
- `participant`
- `lab`
- `device`
- `investigator`
- `literature`

# `enum Seriousness`

**Variants**

- `non_serious`
- `serious`
- `life_threatening`
- `death`

# `enum Expectedness`

**Variants**

- `expected`
- `unexpected`
- `insufficient_evidence`

# `enum BoardDecision`

**Variants**

- `no_signal`
- `monitor`
- `amend_protocol`
- `pause_enrollment`
- `escalate_regulator`

# `struct SubjectRef`

**Fields**

| field | type | descriptor |
|---|---|---|
| `study_id` | `str` |  |
| `subject_id` | `str` |  |
| `site_id` | `str` |  |

# `struct SafetyReport`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `source` | `ReportSource` |  |
| `subject` | `SubjectRef` |  |
| `received_epoch_s` | `i64` |  |
| `narrative` | `str` |  |
| `attachments` | `list[str]` |  |

# `struct AdverseEvent`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `str` |  |
| `subject` | `SubjectRef` |  |
| `term` | `str` |  |
| `seriousness` | `Seriousness` |  |
| `expectedness` | `Expectedness` |  |
| `onset_epoch_s` | `Option[i64]` |  |
| `narrative_summary` | `str` |  |
| `source_report_ids` | `list[str]` |  |

# `struct LabObservation`

**Fields**

| field | type | descriptor |
|---|---|---|
| `subject` | `SubjectRef` |  |
| `code` | `str` |  |
| `value` | `f64` |  |
| `unit` | `str` |  |
| `collected_epoch_s` | `i64` |  |

# `struct ReviewPacket`

**Fields**

| field | type | descriptor |
|---|---|---|
| `event_id` | `str` |  |
| `deidentified_summary` | `str` |  |
| `supporting_reports` | `list[str]` |  |
| `lab_findings` | `list[LabObservation]` |  |
| `uncertainty` | `str` |  |

# `struct BoardApproval`

**Fields**

| field | type | descriptor |
|---|---|---|
| `reviewer_id` | `str` |  |
| `decided_epoch_s` | `i64` |  |
| `decision` | `BoardDecision` |  |
| `rationale` | `str` |  |

# `def is_serious`

```sema
def is_serious(event: AdverseEvent) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `event` | `AdverseEvent` |

**Returns** `bool`

**Effects** `!{}`

# `def requires_rapid_review`

```sema
def requires_rapid_review(event: AdverseEvent) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `event` | `AdverseEvent` |

**Returns** `bool`

**Effects** `!{}`

# `def same_subject`

```sema
def same_subject(a: SubjectRef, b: SubjectRef) -> bool !{}
```

**Parameters**

| name | type |
|---|---|
| `a` | `SubjectRef` |
| `b` | `SubjectRef` |

**Returns** `bool`

**Effects** `!{}`



# `intake`

# `struct ParsedSafetyFile`

**Fields**

| field | type | descriptor |
|---|---|---|
| `report_id` | `str` |  |
| `extracted_text` | `str` |  |
| `sha256` | `str` |  |

# `def extract_adverse_event`

```sema
simulate def extract_adverse_event(report: SafetyReport) -> AdverseEvent
```

**Parameters**

| name | type |
|---|---|
| `report` | `SafetyReport` |

**Returns** `AdverseEvent`

# `def parse_attachment`

```sema
def parse_attachment(path: str, report_id: str) -> ParsedSafetyFile !{fs.read, ffi.call}
```

**Parameters**

| name | type |
|---|---|
| `path` | `str` |
| `report_id` | `str` |

**Returns** `ParsedSafetyFile`

**Effects** `!{fs.read, ffi.call}`

# `def possible_duplicate`

```sema
def possible_duplicate(a: AdverseEvent, b: AdverseEvent) -> bool !{model.invoke, model.embed}
```

**Parameters**

| name | type |
|---|---|
| `a` | `AdverseEvent` |
| `b` | `AdverseEvent` |

**Returns** `bool`

**Effects** `!{model.invoke, model.embed}`

# `def merge_events`

```sema
def merge_events(existing: AdverseEvent, incoming: AdverseEvent) -> AdverseEvent !{model.invoke, model.embed}
```

**Parameters**

| name | type |
|---|---|
| `existing` | `AdverseEvent` |
| `incoming` | `AdverseEvent` |

**Returns** `AdverseEvent`

**Effects** `!{model.invoke, model.embed}`

# `def intake_reports`

```sema
def intake_reports(reports: list[SafetyReport], prior: list[AdverseEvent]) -> list[AdverseEvent] !{model.invoke, model.embed, fs.read, ffi.call}
```

**Parameters**

| name | type |
|---|---|
| `reports` | `list[SafetyReport]` |
| `prior` | `list[AdverseEvent]` |

**Returns** `list[AdverseEvent]`

**Effects** `!{model.invoke, model.embed, fs.read, ffi.call}`



# `main`

# `def fetch_safety_reports`

```sema
def fetch_safety_reports(url: str) -> list[SafetyReport] !{net.connect}
```

**Parameters**

| name | type |
|---|---|
| `url` | `str` |

**Returns** `list[SafetyReport]`

**Effects** `!{net.connect}`

# `def read_events`

```sema
def read_events(path: str) -> list[AdverseEvent] !{fs.read}
```

**Parameters**

| name | type |
|---|---|
| `path` | `str` |

**Returns** `list[AdverseEvent]`

**Effects** `!{fs.read}`

# `def read_labs`

```sema
def read_labs(path: str) -> list[LabObservation] !{fs.read}
```

**Parameters**

| name | type |
|---|---|
| `path` | `str` |

**Returns** `list[LabObservation]`

**Effects** `!{fs.read}`

# `def load_trial_inputs`

```sema
def load_trial_inputs() -> tuple[list[SafetyReport], list[AdverseEvent], list[LabObservation]] !{fs.read, net.connect}
```

**Returns** `tuple[list[SafetyReport], list[AdverseEvent], list[LabObservation]]`

**Effects** `!{fs.read, net.connect}`

# `def main`

```sema
def main() -> None !{fs.read, fs.write, net.connect, ffi.call, model.invoke, model.embed, code.patch, observe.record}
```

**Returns** `None`

**Effects** `!{fs.read, fs.write, net.connect, ffi.call, model.invoke, model.embed, code.patch, observe.record}`



# `models`



# native builtins

Ambient constructors and tensor/embedding builtins — no import required.

# rational

## `QQ(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `QQ(1, 3)`

## `Rational(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `Rational(2, 4)`

## `rational(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `rational(0.5)`

# tensor

## `tensor(data) -> Tensor`

Build a Tensor from nested numeric data.

- domain: nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements
- shape: constructor
- returns: `Tensor`
- example: `tensor([1.0, 2.0])`

## `matmul(a, b) -> Tensor`

Matrix product (or matrix·vector), shape-checked.

- domain: 2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise
- shape: contraction
- returns: `Tensor`
- example: `matmul(eye(2), ones([2, 2]))`

## `dot(a, b) -> float`

Dot product of two vectors.

- domain: two equal-length 1-D vectors (bounded reduction work)
- shape: reduction
- returns: `float`
- example: `dot(tensor([1.0, 2.0]), tensor([3.0, 4.0]))`

## `zeros(shape) -> Tensor`

Tensor of zeros with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `zeros([2, 3])`

## `ones(shape) -> Tensor`

Tensor of ones with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `ones(3)`

## `eye(n) -> Tensor`

n×n identity matrix.

- domain: one nonnegative exact int dimension (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `eye(2)`

## `arange(stop) -> Tensor`

1-D tensor of 0.0..stop-1.

- domain: exact integer stop (negative yields an empty tensor; bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `arange(4)`

## `shape(value) -> list[int]`

Dimensions of a tensor as a list of ints.

- domain: a Tensor/Embedding/list (scalars report [])
- shape: introspection
- returns: `list[int]`
- example: `shape(zeros([2, 3]))`

# embedding

## `embed(text) -> Tensor`

Embed text as a rank-1 tensor via the configured embedding seam.

- domain: any string (deterministic hash embedder unless a model is configured)
- shape: constructor
- returns: `Tensor`
- effects: `model.embed`
- example: `embed("sema native registry")`

# reduction

## `mean(values) -> int | rational | float`

Mean; exact rational for exact inputs, float once any float enters.

- domain: non-empty iterable of finite numbers
- shape: reduction
- returns: `int | rational | float`
- example: `mean([1.0, 2.0, 4.0])`

## `sum(values, start?) -> int | rational | float`

Sum; exact for exact inputs, float once any float enters.

- domain: iterable of finite numbers, plus an optional start value
- shape: reduction
- returns: `int | rational | float`
- keywords: `start`
- example: `sum([1, 2, 3], start=4)`



# equation operators

Differential operators available inside `equation:` blocks (LANGUAGE §5.28) — not `math.` members.

# equation

## `jacobian(target) -> Matrix`

Jacobian matrix ∂f_i/∂x_j via forward-mode dual numbers.

- domain: vector-valued expression over free scalar variables (bounded seed/work)
- shape: differential
- returns: `Matrix`
- example: `jacobian([x^2, x * y])`

## `hessian(target) -> Matrix`

Hessian matrix via central differences of the exact dual gradient.

- domain: scalar expression with &gt;= 1 free variable (bounded cubic work)
- shape: differential
- returns: `Matrix`
- example: `hessian(x^2 + y^2)`



# math (native)

Scientific stdlib namespace — bring it in with `import math` (LANGUAGE §5.32).

# unary

## `math.cos(x) -> float | Tensor`

Cosine of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cos(0.5)`

## `math.sin(x) -> float | Tensor`

Sine of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sin(0.5)`

## `math.tan(x) -> float | Tensor`

Tangent of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.tan(0.5)`

## `math.acos(x) -> float | Tensor`

Arc cosine, in radians.

- domain: x in [-1, 1]
- shape: elementwise
- returns: `float | Tensor`
- example: `math.acos(0.5)`

## `math.asin(x) -> float | Tensor`

Arc sine, in radians.

- domain: x in [-1, 1]
- shape: elementwise
- returns: `float | Tensor`
- example: `math.asin(0.5)`

## `math.atan(x) -> float | Tensor`

Arc tangent, in radians.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.atan(0.5)`

## `math.cosh(x) -> float | Tensor`

Hyperbolic cosine.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cosh(0.5)`

## `math.sinh(x) -> float | Tensor`

Hyperbolic sine.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sinh(0.5)`

## `math.tanh(x) -> float | Tensor`

Hyperbolic tangent.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.tanh(0.5)`

## `math.acosh(x) -> float | Tensor`

Inverse hyperbolic cosine.

- domain: x &gt;= 1
- shape: elementwise
- returns: `float | Tensor`
- example: `math.acosh(1.5)`

## `math.asinh(x) -> float | Tensor`

Inverse hyperbolic sine.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.asinh(0.5)`

## `math.atanh(x) -> float | Tensor`

Inverse hyperbolic tangent.

- domain: x in (-1, 1)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.atanh(0.5)`

## `math.exp(x) -> float | Tensor`

e raised to x.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.exp(1.0)`

## `math.exp2(x) -> float | Tensor`

2 raised to x.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.exp2(3.0)`

## `math.expm1(x) -> float | Tensor`

exp(x) - 1, accurate near zero.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.expm1(0.5)`

## `math.ln(x) -> float | Tensor`

Natural logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.ln(2.0)`

## `math.log2(x) -> float | Tensor`

Base-2 logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log2(8.0)`

## `math.log10(x) -> float | Tensor`

Base-10 logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log10(100.0)`

## `math.log1p(x) -> float | Tensor`

ln(1 + x), accurate near zero.

- domain: x &gt; -1
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log1p(0.5)`

## `math.sqrt(x) -> float | Tensor`

Square root.

- domain: x &gt;= 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sqrt(2.0)`

## `math.cbrt(x) -> float | Tensor`

Cube root (defined for negative x).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cbrt(-8.0)`

## `math.abs(x) -> float | Tensor`

Absolute value (float kernel).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.abs(-2.5)`

## `math.fabs(x) -> float | Tensor`

Absolute value (float kernel; alias of abs).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.fabs(-2.5)`

## `math.fract(x) -> float | Tensor`

Fractional part (x - trunc(x)).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.fract(2.75)`

## `math.degrees(x) -> float | Tensor`

Radians to degrees.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.degrees(1.0)`

## `math.rad2deg(x) -> float | Tensor`

Radians to degrees (alias of degrees).

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.rad2deg(1.0)`

## `math.radians(x) -> float | Tensor`

Degrees to radians.

- domain: finite real x (degrees)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.radians(180.0)`

## `math.deg2rad(x) -> float | Tensor`

Degrees to radians (alias of radians).

- domain: finite real x (degrees)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.deg2rad(180.0)`

## `math.recip(x) -> float | Tensor`

Reciprocal 1/x.

- domain: x != 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.recip(4.0)`

## `math.sign(x) -> float | Tensor`

Sign of x as -1.0, 0.0 (signed zero), or 1.0.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sign(-3.5)`

## `math.sgn(x) -> float | Tensor`

Sign of x (alias of sign).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sgn(-3.5)`

## `math.erf(x) -> float | Tensor`

Gauss error function.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.erf(0.5)`

## `math.erfc(x) -> float | Tensor`

Complementary error function 1 - erf(x).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.erfc(0.5)`

## `math.gamma(x) -> float | Tensor`

Gamma function Γ(x).

- domain: finite real x, not a nonpositive integer; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.gamma(4.5)`

## `math.lgamma(x) -> float | Tensor`

Natural log of |Γ(x)|.

- domain: finite real x, not a nonpositive integer
- shape: elementwise
- returns: `float | Tensor`
- example: `math.lgamma(4.5)`

## `math.log(x, base?) -> float | Tensor`

Natural logarithm, or the base-`base` logarithm with two arguments.

- domain: x &gt; 0; base &gt; 0 and base != 1 when given
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log(81.0, 3.0)`

# binary

## `math.atan2(y, x) -> float | Tensor`

Arc tangent of y/x using both signs to pick the quadrant.

- domain: finite reals (signed zeros respected)
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.atan2(0.75, -0.25)`

## `math.hypot(x, y) -> float | Tensor`

Euclidean norm sqrt(x² + y²) without intermediate overflow.

- domain: finite reals; result must stay finite
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.hypot(3.0, 4.0)`

## `math.copysign(magnitude, sign) -> float | Tensor`

Magnitude of the first argument with the sign of the second.

- domain: finite reals
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.copysign(3.0, -0.0)`

## `math.pow(base, exponent) -> float | Tensor`

base raised to exponent (float power).

- domain: finite reals; negative base needs an integral exponent; result must stay finite
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.pow(2.0, 10.5)`

## `math.fmod(x, y) -> float | Tensor`

C-style remainder with the sign of x.

- domain: finite reals, y != 0
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.fmod(-7.5, 2.0)`

## `math.remainder(x, y) -> float | Tensor`

IEEE 754 remainder (nearest-multiple, ties to even).

- domain: finite reals, y != 0
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.remainder(7.0, 2.0)`

## `math.nextafter(x, toward) -> float | Tensor`

Next representable f64 after x toward the second argument.

- domain: finite reals
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.nextafter(1.0, 2.0)`

# integer

## `math.factorial(n) -> int`

n! with checked i64 overflow.

- domain: int 0 &lt;= n &lt;= 20 (i64 result)
- shape: scalar
- returns: `int`
- example: `math.factorial(12)`

## `math.comb(n, k) -> int`

Binomial coefficient C(n, k) with checked i64 overflow.

- domain: ints n &gt;= 0, k &gt;= 0 (0 when k &gt; n)
- shape: scalar
- returns: `int`
- example: `math.comb(10, 3)`

## `math.perm(n, k?) -> int`

Partial permutations P(n, k) with checked i64 overflow.

- domain: ints n &gt;= 0, k &gt;= 0 (k defaults to n; 0 when k &gt; n)
- shape: scalar
- returns: `int`
- example: `math.perm(10, 3)`

## `math.gcd(values...) -> int`

Greatest common divisor of the arguments.

- domain: any i64 ints (absolute values; 0 with no arguments)
- shape: scalar
- returns: `int`
- example: `math.gcd(12, 18, 30)`

## `math.lcm(values...) -> int`

Least common multiple of the arguments with checked i64 overflow.

- domain: any i64 ints (0 if any argument is 0); checked overflow
- shape: scalar
- returns: `int`
- example: `math.lcm(4, 6)`

## `math.isqrt(n) -> int`

Integer square root: floor of the exact square root.

- domain: int n &gt;= 0
- shape: scalar
- returns: `int`
- example: `math.isqrt(17)`

# rounding

## `math.floor(x) -> int | Tensor`

Largest integer &lt;= x.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.floor(2.75)`

## `math.ceil(x) -> int | Tensor`

Smallest integer &gt;= x.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.ceil(2.25)`

## `math.trunc(x) -> int | Tensor`

Integer part of x (toward zero).

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.trunc(-2.75)`

## `math.round(x) -> int | Tensor`

Nearest integer, ties to even.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.round(2.5)`

# tensor

## `math.tensor(data) -> Tensor`

Build a Tensor from nested numeric data.

- domain: nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements
- shape: constructor
- returns: `Tensor`
- example: `math.tensor([1.0, 2.0])`

## `math.matmul(a, b) -> Tensor`

Matrix product (or matrix·vector), shape-checked.

- domain: 2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise
- shape: contraction
- returns: `Tensor`
- example: `math.matmul(math.eye(2), math.ones([2, 2]))`

## `math.dot(a, b) -> float`

Dot product of two vectors.

- domain: two equal-length 1-D vectors (bounded reduction work)
- shape: reduction
- returns: `float`
- example: `math.dot(math.tensor([1.0, 2.0]), math.tensor([3.0, 4.0]))`

## `math.zeros(shape) -> Tensor`

Tensor of zeros with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.zeros([2, 3])`

## `math.ones(shape) -> Tensor`

Tensor of ones with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.ones(3)`

## `math.eye(n) -> Tensor`

n×n identity matrix.

- domain: one nonnegative exact int dimension (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.eye(2)`

## `math.arange(stop) -> Tensor`

1-D tensor of 0.0..stop-1.

- domain: exact integer stop (negative yields an empty tensor; bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.arange(4)`

# reduction

## `math.mean(values) -> int | rational | float`

Mean; exact rational for exact inputs, float once any float enters.

- domain: non-empty iterable of finite numbers
- shape: reduction
- returns: `int | rational | float`
- example: `math.mean([1.0, 2.0, 4.0])`

## `math.sum(values, start?) -> int | rational | float`

Sum; exact for exact inputs, float once any float enters.

- domain: iterable of finite numbers, plus an optional start value
- shape: reduction
- returns: `int | rational | float`
- keywords: `start`
- example: `math.sum([1, 2, 3], start=4)`

# constant

## `math.pi: float`

The circle constant π.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.pi`

## `math.e: float`

Euler's number e.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.e`

## `math.tau: float`

The circle constant τ = 2π.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.tau`

## `math.inf: float`

Positive infinity (f64).

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.inf`

## `math.nan: float`

Quiet NaN (f64).

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.nan`



# `policies`

# `def redact_phi`

```sema
def redact_phi(text: str) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `text` | `str` |

**Returns** `str`

**Effects** `!{}`



# `protocols`



# `review`

# `def draft_review_packet`

```sema
simulate def draft_review_packet(event: AdverseEvent, labs: list[LabObservation]) -> ReviewPacket
```

**Parameters**

| name | type |
|---|---|
| `event` | `AdverseEvent` |
| `labs` | `list[LabObservation]` |

**Returns** `ReviewPacket`

# `def deidentify`

```sema
def deidentify(packet: ReviewPacket) -> ReviewPacket !{}
```

**Parameters**

| name | type |
|---|---|
| `packet` | `ReviewPacket` |

**Returns** `ReviewPacket`

**Effects** `!{}`

# `def prepare_board_packets`

```sema
def prepare_board_packets(events: list[AdverseEvent], labs: list[LabObservation]) -> list[ReviewPacket] !{model.invoke, model.embed, fs.write}
```

**Parameters**

| name | type |
|---|---|
| `events` | `list[AdverseEvent]` |
| `labs` | `list[LabObservation]` |

**Returns** `list[ReviewPacket]`

**Effects** `!{model.invoke, model.embed, fs.write}`

# `def export_board_decision`

```sema
def export_board_decision(packet: ReviewPacket, approval: BoardApproval) -> None !{fs.write, net.connect, model.invoke}
```

**Parameters**

| name | type |
|---|---|
| `packet` | `ReviewPacket` |
| `approval` | `BoardApproval` |

**Returns** `None`

**Effects** `!{fs.write, net.connect, model.invoke}`



# `supervision`

# `struct SafetyRunSummary`

**Fields**

| field | type | descriptor |
|---|---|---|
| `reports` | `int` |  |
| `events` | `int` |  |
| `packets` | `int` |  |
| `degraded` | `bool` |  |

# `def run_safety_batch`

```sema
def run_safety_batch(reports: list[SafetyReport], prior: list[AdverseEvent], labs: list[LabObservation]) -> SafetyRunSummary !{fs.read, fs.write, ffi.call, model.invoke, model.embed, code.patch}
```

**Parameters**

| name | type |
|---|---|
| `reports` | `list[SafetyReport]` |
| `prior` | `list[AdverseEvent]` |
| `labs` | `list[LabObservation]` |

**Returns** `SafetyRunSummary`

**Effects** `!{fs.read, fs.write, ffi.call, model.invoke, model.embed, code.patch}`


