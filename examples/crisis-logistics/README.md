# Crisis Logistics

The portable entry is a **synthetic offline coordination exercise**, not a live
emergency-response service. It reads actual checked-in JSON files through typed
boundaries, merges pre-normalized incidents, reserves scarce capacity across
competing needs, and writes a cautious public exercise briefing. All proposals
require human approval; no deployment, live routing, or responder movement occurs.

## Portable profile

Run the project with the current Sema CLI from an isolated project directory:

```sh
SEMA_STRICT=1 sema check .
SEMA_STRICT=1 sema run .
SEMA_STRICT=1 sema assure . --grade silver
```

The `fixture-offline` entry uses the reproducible epoch timestamp `1760000000`
and does not call a model, embedding provider, internal agency endpoint or native
route backend. Its silver assurance exercises local input and planning behavior,
not calibrated model grounding, privacy, geocoding or real disaster outcomes.

Admitted input files are:

- `inbound/reports.json`: explicitly synthetic reports paired with normalized
  typed incident records. Exact canonical incident IDs drive merging; this is
  not natural-language incident extraction or semantic deduplication.
- `config/resources.json`: synthetic resources with availability and capacity.
- `state/incidents.json`: prior synthetic incident state; it remains an input.
- `config/route-risks.json`: checked synthetic resource/incident route-risk pairs.
  This is an offline hazard table, not a geographic routing engine.

Missing or malformed files, invalid enums/coordinates/hazards, duplicate IDs and
route keys, future-dated prior/incoming incidents, and unknown route references fail admission rather than becoming an
empty successful batch. Changed file contents change the admitted records and
planning results. Severity never decreases on merge, and provenance is a stable
union of prior and incoming report IDs.

Each proposal reserves **one capacity unit for one incident within the cycle**.
Resources are not reused after exhaustion. Exact resource-kind compatibility,
availability, response deadlines, blocked segments and table coverage are hard
constraints. Incidents are considered by deadline, opening time and ID; candidates
use deterministic ETA/hazard/distance scoring with resource-ID tie breaking.
Missing route pairs remain unfilled; no risk or route is fabricated.

The checked-in fixture reads three reports and retains three incidents. The
life-safety medical incident reserves the sole ambulance unit; a competing
medical incident and a flood incident with a blocked boat route remain unfilled.
Assignments are `proposed`, never automatically approved.

## Actual result and artifacts

`main` returns the typed fixture profile, input provenance, cycle and publication
result. Provenance contains the actual SHA256 digests of all four admitted input
files, so raw report/attachment-reference changes remain inspectable even when
the explicitly supplied normalized candidate is unchanged. Digests are byte
provenance, not extraction or attachment parsing evidence.
`state/last-cycle.json` persists that provenance, profile, fixed timestamp,
complete snapshot, incidents, dispatch plan and publication status.
Accepted public output is `out/public/briefing-<incident-set-hash>.json`.

The offline briefing uses only an approved constant exercise template and exact
incident provenance. Hard template/provenance gates precede all public writes.
A denied candidate is returned without any public write. The undecorated root
then invokes a separate private `CrisisService` persistence operation to write
`state/quarantine/briefing-<candidate-hash>.json`, with its reason and a content-removed
briefing. The attempted candidate is bound by its path hash, not retained text. Only accepted candidates enter `out/public/**`; rejected cases assert
their accepted public path is absent. Quarantine is not merely a journal event.
These exact structural gates do not establish general
semantic safety or replace real grounding/privacy review.

The reachable live publisher also requires nonempty unique current source IDs
and a hard combined grounding/action-safety/privacy verdict before any public
write. Its drafting monitor alone never authorizes publication. Genuine calibrated
judges remain external prerequisites. Private quarantine persistence is explicit
in the caller; no event subscriber smuggles private-write authority into PublicComms.

Tests exercise actual nonempty execution and parsed artifacts, changed files,
missing/malformed inputs, invalid typed data, competing capacity, unavailable,
blocked, absent and overdue routes, severity/provenance preservation, and actual
accepted/quarantined publication. Negative assertions are outside caught bodies.

## External boundaries

The model-assisted operators retained in `ingest.sema` and `dispatch.sema` are
**not an admitted live entry profile**. Genuine use requires configured model
writers, incident/public safety judges and embeddings, independently calibrated
grounding/privacy evidence, approved agency access and trusted normalization.
No genuine route backend is supplied here: a `geos.routing` declaration cannot
establish an implemented provider. Live routes must be supplied by an admitted
real integration before any live routing claim is made.

Private coordination and public publication retain separate `CrisisService` and
`PublicComms` scopes; the root must not meet those policies into one incompatible
authority envelope. The existing failed-replay heal gate remains closed until a
real replay harness supplies evidence. No fixture outcome authorizes live
healing, public emergency advice, or dispatch approval.

`run_fixture` accepts explicit report/resource/prior/route file paths for permanent
actual-file consumers; omitted paths select the four checked-in inputs above.
The future-prior, missing and malformed entry regressions compare existing
accepted public/state digests to prove denial leaves them unchanged. The
`state/future-incidents.json` negative fixture is admitted test input, never output.
