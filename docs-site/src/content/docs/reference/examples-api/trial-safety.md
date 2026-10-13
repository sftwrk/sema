---
title: "trial-safety"
description: "Synthetic pseudonymous fixture. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 49
---

> Synthetic pseudonymous fixture. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **gold**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

Read the maintained [project README and prerequisites](https://github.com/Xpitfire/sema/blob/main/examples/trial-safety/README.md) before running.

## Profiles and prerequisites

- **synthetic-pseudonymous-fixture**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{"SEMA_DETERMINISTIC":"1"}`.

## Source preview

Named real-context fragment: [`examples/trial-safety/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/trial-safety/src/main.sema), lines 1–80 of 273. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
from trial_safety.domain import AdverseEvent, BoardApproval, BoardDecision, Expectedness, LabObservation, ReviewPacket, SafetyReport, Seriousness, SubjectRef, labs_for_subject
from trial_safety.inputs import read_safety_reports, read_events, read_labs
from trial_safety.intake import intake_reports
from trial_safety.fixture_provider import fixture_generate, fixture_judge
from trial_safety.policies import TrialSafetyOps, redact_phi
from trial_safety.review import export_board_decision, prepare_board_packets, publish_board_packet
from trial_safety.supervision import SafetyRunSummary, run_safety_batch

assure gold

@TrialSafetyOps
pub def load_trial_inputs() -> tuple[list[SafetyReport], list[AdverseEvent], list[LabObservation]] !{fs.read}:
    # Explicit local synthetic profile. No silent empty feed or EDC fetch claim.
    return (read_safety_reports("inbound/safety-reports.json"), read_events("state/adverse-events.json"), read_labs("state/labs.json"))

@TrialSafetyOps
pub def main() -> SafetyRunSummary !{fs.read, fs.write, ffi.call, model.invoke, model.embed, code.patch, observe.record}:
    reports, prior, labs = load_trial_inputs()
    summary = run_safety_batch(reports, prior, labs)
    log.info("synthetic safety batch complete", reports=summary.reports, packets=summary.packets, quarantined=summary.quarantined)
    return summary

test "typed input files preserve nested identities enum labels and nullable onset":
    reports, events, labs = load_trial_inputs()
    ensure len(reports) == 3
    ensure reports[0].id == "report-a"
    ensure reports[0].subject == SubjectRef(study_id="SYNTH-STUDY-A", subject_id="PSEUDO-001", site_id="SITE-X")
    ensure reports[1].subject == SubjectRef(study_id="SYNTH-STUDY-B", subject_id="PSEUDO-001", site_id="SITE-Y")
    ensure events[0].seriousness == Seriousness.life_threatening
    ensure events[0].expectedness == Expectedness.unexpected
    ensure events[0].onset_epoch_s == Some(1700000100)
    ensure labs[0].value == 17.0
    ensure len(labs) == 5

test "changing actual report and lab files changes admitted intake results":
    reports, prior, labs = load_trial_inputs()
    original = reports[0]
    changed_narrative = json.stringify({"fixture": "synthetic-v1", "term": "headache", "seriousness": "non_serious", "expectedness": "expected", "onset_epoch_s": None, "summary": "Reported different synthetic headache; causality undetermined."})
    changed = SafetyReport(id="changed-report", source=original.source, subject=original.subject, received_epoch_s=original.received_epoch_s, narrative=changed_narrative, attachments=[])
    fs.write("state/changed-reports.json", json.stringify([changed]))
    actual = intake_reports(read_safety_reports("state/changed-reports.json"), [])
    ensure len(actual) == 1
    ensure actual[0].id == "evt-changed-report"
    ensure actual[0].term == "headache"
    ensure actual[0].onset_epoch_s == None
    changed_lab = LabObservation(subject=labs[0].subject, code=labs[0].code, value=123.0, unit=labs[0].unit, collected_epoch_s=labs[0].collected_epoch_s)
    fs.write("state/changed-labs.json", json.stringify([changed_lab]))
    projected = labs_for_subject(read_labs("state/changed-labs.json"), original.subject)
    ensure projected == [changed_lab]
    ensure projected != labs_for_subject(labs, original.subject)
    changed_batch = prepare_board_packets(prior, read_labs("state/changed-labs.json"))
    ensure changed_batch.quarantined == []
    ensure changed_batch.accepted[0].lab_findings == [changed_lab]
    changed_packet = json.read("out/board/evt-a.json")
    ensure changed_packet["lab_findings"][0]["value"] == 123.0

test "missing malformed nested enum option and lab inputs fail instead of empty success":
    mut missing = false
    expect value = read_safety_reports("inbound/absent-reports.json"):
        missing = false
    except IoError as error:
        missing = true
    ensure missing
    mut malformed = false
    expect value = read_safety_reports("inbound/malformed.json"):
        malformed = false
    except JsonError as error:
        malformed = true
    ensure malformed
    mut nested = false
    expect value = read_safety_reports("inbound/missing-subject-site.json"):
        nested = false
    except TypeError as error:
        nested = true
    ensure nested
    mut invalid_enum = false
    expect value = read_events("inbound/invalid-event-enum.json"):
        invalid_enum = false
    except TypeError as error:
        invalid_enum = true
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/trial-safety) contains 12 admitted source files and 16 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `assurance`
- `domain`
- `fixture_provider`
- `inputs`
- `intake`
- `main`
- `models`
- `native-agent`
- `native-binary`
- `native-clock`
- `native-code`
- `native-config`
- `native-crypto`
- `native-csv`
- `native-db`
- `native-env`
- `native-event`
- `native-fs`
- `native-http`
- `native-io`
- `native-json`
- `native-log`
- `native-mcp`
- `native-memory`
- `native-net`
- `native-observe`
- `native-package`
- `native-path`
- `native-physics`
- `native-proc`
- `native-protocol`
- `native-receiver-bytes`
- `native-receiver-code`
- `native-receiver-dict`
- `native-receiver-list`
- `native-receiver-model`
- `native-receiver-physics-field`
- `native-receiver-physics-group`
- `native-receiver-physics-network`
- `native-receiver-physics-particles`
- `native-receiver-quantity`
- `native-receiver-signal`
- `native-receiver-str`
- `native-receiver-structtype`
- `native-receiver-task`
- `native-receiver-tensor`
- `native-semantic`
- `native-simulation`
- `native-skills`
- `native-sql`
- `native-stream`
- `native-toml`
- `native-tools`
- `native-truth`
- `native-ui`
- `native-yaml`
- `policies`
- `protocols`
- `review`
- `supervision`
- `templates`
