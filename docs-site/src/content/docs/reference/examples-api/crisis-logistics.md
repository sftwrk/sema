---
title: "crisis-logistics"
description: "Offline route fixture. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 17
---

> Offline route fixture. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

Read the maintained [project README and prerequisites](https://github.com/Xpitfire/sema/blob/main/examples/crisis-logistics/README.md) before running.

## Profiles and prerequisites

- **offline-route-fixture**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/crisis-logistics/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/crisis-logistics/src/main.sema), lines 1–27 of 27. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
from crisis_logistics.dispatch import PublicationResult, fixture_briefing, publish_fixture_briefing
from crisis_logistics.inputs import InputProvenance, load_inputs
from crisis_logistics.supervision import CrisisCycleResult, persist_cycle, persist_quarantine, run_coordination_cycle

assure silver

pub struct FixtureRun:
    profile: str
    input_provenance: InputProvenance
    cycle: CrisisCycleResult
    publication: PublicationResult

pub def run_fixture(reports_path: str = "inbound/reports.json", resources_path: str = "config/resources.json", incidents_path: str = "state/incidents.json", routes_path: str = "config/route-risks.json") -> FixtureRun !{fs.read, fs.write}:
    now_epoch_s = 1760000000
    inputs = load_inputs(now_epoch_s, reports_path, resources_path, incidents_path, routes_path)
    ensure len(inputs.reports) > 0 and len(inputs.resources) > 0 and len(inputs.prior_incidents) > 0
    cycle = run_coordination_cycle(inputs.reports, inputs.resources, inputs.prior_incidents, now_epoch_s, inputs.routes)
    publication = publish_fixture_briefing(fixture_briefing(cycle.incidents), cycle.incidents)
    if publication.status == "quarantined":
        persist_quarantine(publication)
    persist_cycle(cycle, publication, inputs.provenance)
    return FixtureRun(profile="fixture-offline", input_provenance=inputs.provenance, cycle=cycle, publication=publication)

def main() -> FixtureRun !{fs.read, fs.write}:
    # Undecorated root delegates private coordination and public communication
    # to separate policy scopes, rather than their incompatible policy meet.
    return run_fixture()
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/crisis-logistics) contains 9 admitted source files and 5 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `assurance`
- `dispatch`
- `domain`
- `ingest`
- `inputs`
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
- `supervision`
