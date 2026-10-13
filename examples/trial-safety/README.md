# Trial Safety

Executable **synthetic-fixture** consumer example for pseudonymous adverse-event intake and independent safety-board packet preparation. It is not a medical-decision engine, clinical validation, PHI certification or regulatory approval system.

## Portable profile

The checked-in `sema.toml` explicitly selects deterministic execution; `src/fixture_provider.sema` registers scripted generation and verdict providers. No environment variable, model download, Python package, EDC connection or network service is required for this portable profile. The fixture provider only accepts the named extraction/packet operations and recognized claims; unsupported operations fail rather than falling back to model-shaped invented evidence. `SEMA_DETERMINISTIC=1` may be supplied explicitly by the release lane, but does not change the evidence grade into medical validation. Gold is the language assurance target, not a clinical approval grade. Hard extraction checks run on the admitted returned candidate; finite fixture narratives are not advertised as universally generatable signature properties.

Run with the current repository CLI against a fresh isolated project copy:

```sh
target/debug/sema check /path/to/isolated/trial-safety
SEMA_STRICT=1 target/debug/sema run /path/to/isolated/trial-safety
SEMA_STRICT=1 target/debug/sema assure /path/to/isolated/trial-safety --grade gold
```

The default main reads actual local files:

- `inbound/safety-reports.json`: three explicitly synthetic reports. The narratives contain structured synthetic scenario fields, not free-text clinical inference evidence. Attachment lists are empty.
- `state/adverse-events.json`: a prior life-threatening event for the first pseudonymous subject.
- `state/labs.json`: five synthetic lab observations, including unrelated subject/site observations that must never enter the wrong packet.

Typed function admission recursively decodes nested `SubjectRef` records, enum labels and numeric/null onset Options and rejects missing/extra fields and invalid scalar values. Raw report-received, event-onset and lab-collected timestamps pass checked `machine_int` conversion before recursive admission: fractional and out-of-i64 values fail, never truncate or saturate. Lab measurements remain finite f64, including fractional values such as 17.125; tagged NaN and either infinity fail before packet projection. Onset accepts JSON null, an exact bounded integer, or exactly `{"Some": [epoch]}` with one checked timestamp payload. Reconstruction runs domain invariants. Missing or malformed input files do not become an empty successful batch. Ordinary output encodes a present Option as `{"Some": [epoch]}`.

## Results and hard publication boundaries

`main()` returns `SafetyRunSummary`. Default fixture expectations are three reports, three events, two accepted packets, zero quarantines and no supervised degradation. The second serious subject deliberately has the same pseudonym and narrative as the first but different study/site coordinates, proving the actual intake does not merge across subjects.

`state/last-safety-batch.json` contains the explicit profile, summary, full typed events, accepted packets and quarantine records. `out/board/evt-a.json` and `out/board/evt-report-b.json` are the actual accepted packets. The first preserves the prior event ID, life-threatening seriousness and unexpectedness, earliest onset, stable report provenance and only its own ALT/AST findings; the second contains only its subject's ALT finding. Non-serious `evt-report-c` has no board packet. The synthetic labeled name is masked, and fixture-accepted summaries contain no treatment instructions. Acceptance means these exact scripted consumer checks passed, not clinical approval.

Extraction drift observes one boolean channel per seriousness/expectedness
category, not unsupported enum-valued scores or invented ordinal severity. The bounded fixture provider still
rejects supervision-healing prompts; it cannot fabricate a repair or approval.

The labeled-identifier scanner traverses character positions with finite
input-length-derived iterators, including whitespace lookahead. It does not
rely on mutable cursor increments for termination, cap or truncate narratives,
or omit privacy mutations. Matching remains case-insensitive and
Unicode-alphanumeric-boundary-aware; `:`, `=` and `#` start masking after a
label and optional non-newline whitespace. Masking replaces alphanumeric
characters only and resets at newline, comma, semicolon or pipe. Unlabeled
clinical text and character count are preserved. Regression tests include
4,096 whitespace characters, missing delimiters, newline lookahead boundaries,
Unicode identifiers and Unicode false-prefix exclusions. These are software
regressions, not evidence of clinical deidentification completeness.

Input reports and prior events require globally unique IDs within each feed. Generated IDs cannot collide with a different prior event/subject. Final event IDs are preflighted across the entire batch before the first board write, including non-serious rows; publication paths use nonempty ASCII alphanumeric/hyphen/underscore IDs only. Publication then enforces exact event/provenance/lab correspondence, then hard grounding and privacy verdict branches. Any deny returns before the packet write and is both journaled and included in parsed quarantine evidence. Tests exercise actual nonempty main artifacts, changed report/lab files, missing/malformed files, invalid nested identities/enums/Options/lab values, identical narratives across study/site coordinates, treatment/privacy denies, unrelated-lab rejection and `BoardDecision.no_signal` rejection. Negative exception assertions are outside the caught bodies. Drift monitors are observational, not clinical or publication guarantees. The existing replay/heal gate remains closed until genuine failed-batch replay evidence exists.

## External prerequisites — not portable coverage

- Real clinical extraction, duplicate classification, medical grounding and privacy judgment require genuine admitted model/verifier adapters, immutable real model artifacts and independently validated calibration datasets. The existing illustrative model IDs/revision/calibration labels are not provisioned model evidence. Scripted fixture verdicts do not measure medical accuracy or calibrated PHI safety.
- Human `BoardApproval` is separate from packet generation. Main never invents or exports an approval. `export_board_decision` rejects `no_signal`; an authorized separate regulatory scope must receive the real human decision and connect to `https://regulator-gateway.internal:443/safety`. A real endpoint, TLS/network admission and an actual 2xx response are prerequisites; non-2xx is failure. The fixture judge always denies regulatory authorization; no synthetic provider verdict can stand in for human approval. The default intake root is not a regulator-export entry profile. A local fixture cannot certify regulator receipt.
- `native import python.isolated.pdf as pdf` is only a foreign declaration. It does not establish a working PDF parser or process isolation. Local narrative fixtures do not invoke `parse_attachment`. Genuine attachment coverage requires an implemented admitted PDF adapter, its isolation implementation and real hostile-document/error-path evidence.

Use synthetic data only. No treatment, enrollment action, causality decision, clinical approval or live regulator/hardware evidence is asserted by this example.

Additional checked-in `inbound/nonfinite-lab-*.json`, duplicate report/prior/final
identity fixtures and cross-subject generated-ID collision files are rejection
inputs. Permanent assurance consumes their actual bytes and asserts no board
write, including a valid first candidate before a later duplicate. These files
must be copied into fresh acceptance roots along with the three normal inputs
and malformed/nested/enum/onset fixtures. Test-created `state/changed-*.json` and
all `out/**` artifacts remain excluded from source/data admission.
