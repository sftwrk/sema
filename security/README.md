# Sema release security evidence

Run `bash scripts/security-release-gate.sh` from the repository root. The gate
checks the exact 13-lock inventory, reviewed source surfaces, Rust policy,
non-Rust provenance/licenses, and offline OSV databases. It fails closed.

The following July 2026 snapshot is historical evidence, not a current pass:
it reported no unignored findings in its then-covered 11 locks and zero
review-debt occurrences across 607 dependency occurrences. Those reviews have
expired; changed identities and source surfaces require fresh review.

- The historical snapshot recorded 64 wheel-backed Python release identities:
  32 bound a cached wheel by its verified hash, 10 bound the exact immutable locked URL,
  and 22 bind a freshly fetched wheel by its lock SHA-256. Their evidence is
  the SHA-256 of the primary license artifact (`LICENSE*`/`COPYING*` under
  `*.dist-info/`, else `METADATA` when it declares license fields), with RECORD,
  package identity, reviewer, and expiry verified per row.
- The historical snapshot recorded 28 MPL/LGPL scoped decisions in
  `security/copyleft-obligations.tsv` (`reviewed-not-redistributed`): each row
  pins the license expression, obligation class (MPL-2.0 file-level or
  LGPL-3.0 relink), an applicability of
  `not-redistributed-in-release-artifacts`, and the machine check
  (`license-release-surfaces.toml:github-cargo-dist:excluded_locks`) that the
  validator re-verifies on every run. There is no blanket copyleft allowance;
  a decision expires like any other review and is rejected if its lock ever
  becomes redistributed.
- `sentencepiece 0.2.1` is the sole exact-release sdist fallback. All 8 locked
  wheels were hash-verified and contain no license member or metadata license
  declaration. The locked sdist hash equals PyPI's published digest, its
  PKG-INFO pins the same name/version, and its Apache-2.0 license bytes are
  separately hashed. The distinct `primary-sdist-license-fetch-verified` kind
  establishes the package-release license evidence while retaining
  `required-if-redistributed`: a distributor of those wheels must restore the
  missing notice rather than treating the sdist evidence as an embedded notice.
  Surface validation fails if that wheel lock is ever marked redistributed.

`security/non-rust-licenses.tsv` binds every UV artifact URL/hash set and every
npm package path/resolved URL/SRI to scope, directness, markers, license,
evidence, owner, deadline, and notice state.
`security/python-license-evidence.tsv` records per-release evidence with an
explicit kind: `primary-artifact-hash-verified` (uv cache revision records the
download SHA-256 equal to the locked artifact hash),
`primary-artifact-url-locked` (revision records the exact immutable locked
artifact URL), `primary-artifact-fetch-verified` (a fetched locked wheel),
`primary-sdist-license-fetch-verified` (the exact allowlisted locked sdist), or
`curated-claim` (registry metadata claim only; never treated as authenticated).
Authenticated rows carry reviewer, review date, and expiry;
the validator rejects a cleared row that lacks the artifact hash, reviewer, or
expiry, and rejects any expired attestation or obligations decision. A review
row cannot be changed to `approved` or `reviewed-not-redistributed` unless the
validator independently derives that state.

No advisory exception is authorized for `paste` or pre-83 setuptools.
The SDK and science-oracle locks pin official CPU PyTorch 2.14.1 and
setuptools 83.0.0; the SDK backend/build group uses the same fixed version.
The Rust graph replaces every `paste` edge with maintained `pastey 0.2.3`
through upstream macro_rules_attribute 0.2.3 and narrowly scoped, manifest-only
third-party source patches. `security/rust-vendor.json` binds the original
archives, complete modified source trees, and unchanged upstream licenses.
`scripts/validate_rust_vendor.py` verifies those trees and includes local
third-party dependencies in attribution; `source = None` does not imply Sema
ownership. See `docs/THIRD-PARTY-PROVENANCE.md` for the import/migration contract.

Metadata resolution is not consumer qualification or a final security pass.
The gate still scans all owned resolution graphs, applies the OSV configuration
to every lock, and rejects duplicate, altered, or expired exceptions.

## Refreshing evidence without inventing approval

Use the exercised Cargo 1.98.0 toolchain for the three current Rust graphs.
The full gate authenticates the seventeen vendored source trees before
excluding their archival lockfiles. The four exact `.gitmodules` paths
(`.harness`, `examples/biological-computer`, `examples/magna-ev-digital-twin`,
`flymatter`) are excluded only when the declaration matches and the index
records each as an unconflicted mode-160000 gitlink. This does not stage or
modify submodules.
`tools/intelligence/package-lock.json` is owned local tooling and is covered;
it is not a Cargo release payload or an authorized npm publication.

Discovery-only commands do not install tools or run dependency scans:

```sh
bash scripts/security-release-gate.sh --list-locks
bash scripts/security-release-gate.sh --list-surfaces
bash scripts/security-release-gate.sh --surface-template
```

The source set includes `.mjs`/`.cjs`, docs-site build scripts and the explicit
MCP compiler/install/CLI/transport/graph/guidance trust boundary. Compare old
and candidate source paths and contents, review every delta, then admit the
hash ledger. Merely regenerating hashes does not approve code.

Before collection, preserve the old TSV and recovery sidecar in the review
bundle. Review exact current artifact-set identities; remove vanished keys
and explicitly seed new Torch/setuptools identities with their actual license
claims and curated placeholders. Never reuse old artifact evidence for a new
identity. Authenticate new artifacts and review their actual notices and scope.
Complete fresh per-identity copyleft decisions separately.

Only after the actual review, supply its reviewer, UTC date and approved
deadline (no more than 92 days; no automatic extension):

```sh
"$PYTHON" scripts/collect_python_license_evidence.py \
  --reviewer "$REVIEWER" --reviewed "$REVIEWED" --expires "$REVIEW_BY" \
  --fetch-missing --recover-cached \
  --recovery-output /tmp/sema-review/python-license-recovery.candidate.json \
  > /tmp/sema-review/python-license-evidence.candidate.tsv
```

`--recover-cached` requires network opt-in when historical cache evidence
vanishes or its URL binding legitimately strengthens to a verified hash.
The latter is recoverable only if source/member and license digest still
match; changed bytes or member remain fatal. Supply an existing sidecar with
`--recovery-evidence` when repeating recovery. Exact original wheel/member/license bytes are mandatory;
the canonical attestation retains historical UV provenance and a resolvable
full prior-row audit record. Failed collection produces no partial TSV or
sidecar. After reviewing and admitting both candidates, regenerate inventory:

```sh
"$PYTHON" scripts/validate_non_rust_licenses.py --template \
  --reviewer "$REVIEWER" --reviewed "$REVIEWED" --review-by "$REVIEW_BY" \
  > /tmp/sema-review/non-rust-licenses.candidate.tsv \
  2> /tmp/sema-review/non-rust-template-review.log
```

The normal sidecar destination is `security/python-license-recovery.json`.
Generation is not legal approval; inventory owner stays `security`, and
the retained `npm-license-review.json` binds the freshly reviewed 273 exact npm
paths to primary tarball identities and original full notice bytes where recovered.
Selected npm inventory evidence digests cover their complete primary record;
other unchanged npm rows retain historical digests and expired deadlines. Runtime,
dev and optional npm scope flags do not mean universally build-only: CodeGraph
bundles Node/grammar implementations and Pagefind ships browser/search/WASM assets.
The approved inventory status reviews declarations, never complete compiled or
transitive payload clearance. Missing tarball license text is recorded, not
replaced with invented attribution. The 120-row Python TSV and recovery JSON are
one admission unit; preserve all recovery markers and full historical rows.
Setuptools 83's top-level MIT evidence does not clear its LGPLv3 autocommand vendor;
Torch's six-term expression does not replace its platform-specific full corpus.
No blanket expiry renewal is supported by these candidate inputs. The legacy
inventory template regenerates dates for all rows and must not be substituted
for exact supported upserts while unchanged primary review remains outstanding.

Inventory owner remains a technical policy role, not legal-owner approval, and
derived license/reason/notice decisions are unchanged. Main runs collector,
validator and vendor regressions, unchanged numerical oracles, real model
consumers, exact packaging/notice admission and the final gate after source
integration. No current gate or consumer pass is asserted here.
The current Torch 2.14.1 pin is also enforced by `ad_oracle`, `jvp_oracle`,
`complex_tensor` and `finite_sets_logic`; their cases and tolerances are
unchanged. These integration targets require fresh execution with the pinned
oracle interpreter; compiling only the math library does not qualify them.

These files provide technical evidence only, not legal advice or clearance.

## Local four-language software SAST

The local/CI security-analysis gate uses Semgrep Community Edition 1.180.0 for
Rust, Opengrep 1.30.2 for JavaScript/TypeScript and Python, and zizmor 1.30.1
for GitHub Actions. This is an openly licensed replacement, NOT CodeQL
equivalence and NOT evidence that CodeQL ran. The CodeQL query repository's MIT
license did not establish permission to use its distributed CLI in private CI;
no CodeQL download or scan was performed during this replacement's preparation.

Rust moved from Opengrep because Opengrep 1.30.2 pins a 2023 tree-sitter-rust
grammar that rejected valid repository source (`None | Some(Value::Int(0..))`
and `unsafe extern "C" { ... }`). Semgrep 1.180.0 vendors tree-sitter-rust
commit `8a1ccae7aaccdc11b04dbd803453e3e9cfd9159b`, whose grammar admits both
half-open range patterns and `unsafe` foreign blocks, and its generic AST
mapping handles both forms. That is source evidence only; the real-engine
fixture and full Rust lane must still execute. No application Rust was
rewritten, excluded or normalized and no parse error is tolerated.

`security/sast/tools.lock.json` pins four host pairs (Linux and Darwin,
arm64 and x86_64), primary release assets, extracted executable bytes,
upstream source archives, full primary licenses, and exact selected rule
bytes/IDs. Opengrep and zizmor bytes were downloaded from GitHub releases and
matched the upstream GitHub release API digests. Semgrep publishes no GitHub
release binaries; its PyPI wheels matched PyPI's SHA-256 digests and each has
a PyPI publish attestation naming GitHub workflow `pro-release.yml` in
`semgrep/semgrep-proprietary`. Only the wheel's native `semgrep-core` and its
complete bundled `libs/` set are installed; the Python CLI and its dependency
graph are never installed or run. This establishes artifact identity, not a
successful execution on any host. Windows and other host pairs are unsupported
by this runner and fail rather than silently selecting another scanner.
Scanner host support does not qualify Sema's platform gates. Linux Semgrep
wheels are `manylinux_2_34` and need glibc 2.34 or newer.

### Setup and execution

The runner supports Python 3.11+; repository qualification selects managed CPython
3.12.12 with `SEMA_WORKFLOW_PYTHON`. Git is required. Use fresh absent directories outside the
source checkout. Setup alone can use the network; scanning and validation
cannot download anything and do not require a cloud account, login, token,
SARIF upload, or GitHub code-scanning entitlement.

```sh
"$SEMA_WORKFLOW_PYTHON" scripts/run_local_sast.py setup --tools-dir /tmp/sema-sast-tools --allow-download
"$SEMA_WORKFLOW_PYTHON" -m unittest discover -s scripts -p test_run_local_sast.py
"$SEMA_WORKFLOW_PYTHON" scripts/test_local_sast_engines.py --tools-dir /tmp/sema-sast-tools --work /tmp/sema-sast-engine-contract
"$SEMA_WORKFLOW_PYTHON" scripts/run_local_sast.py scan --root "$PWD" --tools-dir /tmp/sema-sast-tools --work /tmp/sema-sast-analysis --language all
"$SEMA_WORKFLOW_PYTHON" scripts/run_local_sast.py validate --root "$PWD" --work /tmp/sema-sast-analysis
```

For disconnected setup replace `--allow-download` with `--asset-dir PATH`.
The directory must contain the exact current-platform release/wheel filenames
from the lock, plus `opengrep-source.tar.gz`, `semgrep-source.tar.gz`,
`zizmor-source.tar.gz`, and `rules-source.tar.gz`. Every download/local
artifact is SHA-verified before use; there is no PATH scanner fallback. Setup
retains archives and upstream
notices under its private tool root. Source/notice archives and tool binaries
are not Sema release payloads. Do not publish the private tool directory as
an artifact without a separate complete redistribution-obligations review.

The workflow dispatcher invokes four mandatory `security-analysis` language
phases with the exact same runner, then validates every retained receipt
without rescanning. A single lane does not stand in for the four-language
gate. An all-language run additionally evaluates the whole disposition
inventory in one pass. `SOFTWARE_SAST_PASS` means only the explicitly scoped
software SAST contract. The four operational-only lanes remain UNQUALIFIED;
SAST cannot qualify hardware, real-model routing, regulatory exports or
production operations.

### Rule scope, license and maintenance

The primary engine licenses are LGPL-2.1 (Opengrep and Semgrep) and MIT
(zizmor). Semgrep's v1.180.0 `COPYRIGHT` and engine source headers state
LGPL version 2.1; its Python package metadata declares
`LGPL-2.1-or-later`, and the locked engine is recorded conservatively as
`LGPL-2.1-only`. Semgrep's Darwin wheels carry the same LGPL text as the tag;
its Linux wheels omit any license file, and none of the wheels carry notices
for the bundled shared libraries (for example OpenSSL, curl, GMP, PCRE2,
zstd, tree-sitter, libstdc++). Those libraries are identified only by their
wheel member names, not by separately verified license documents.
Trail of Bits' upstream rule repository explicitly licenses its rules under
AGPLv3; examples can retain different licenses. This gate uses only the 32
YAML rule files (34 rules) in its `rs`, `javascript`, and `python` trees at
commit `31390b3a99c04c81522d1b37c8d1900aa2dd4094`; no sidecar example is
copied into the active rules or treated as AGPL by inference. The latest
upstream commit observed was 2025-11-12. This is an exact snapshot from the
project's maintained public audit-rule repository, not a promise of recent
updates or comprehensive security coverage. Upgrade reviews must check
upstream maintenance, actual license bytes, language support, rule changes,
real engine regression results, and new findings before admitting new hashes.

The archived `opengrep/opengrep-rules` fork was not selected. No Semgrep
registry pack, `p/default`, Semgrep Rules License content, Semgrep Pro engine,
login, noncommercial rule license, moving branch download
or unreviewed rule auto-update is involved. Eleven original Sema-maintained
supplemental rules are explicitly MIT-licensed in
`security/sast/licenses/local-rules-LICENSE`; this narrow license does not
change Sema's proprietary implementation/documentation license. The original
rules cover Rust uninitialized-memory construction, shell execution and
TLS-verification disabling; JS/TS dynamic evaluation, shell execution, TLS
bypass and HTML sinks; and Python dynamic evaluation, shell execution,
unsafe deserialization and TLS bypass. Upstream rules additionally cover
Python scientific/model-loading hazards, Apollo GraphQL configurations,
and Rust panics in Result-returning functions. These are audit patterns,
not proofs that every reported sink is exploitable.

Full primary licenses are retained under `security/sast/licenses`. Rule
sources remain in the hash-bound upstream archive and exact active subset;
complete upstream primary source/notice archives accompany installed tools.
These tooling-only AGPL/LGPL scopes do not relax the existing release
license policy, dependency inventories, or Sema artifact-notice gates.

### Inventory, isolation and completeness

Inventory walks all authored first-party source surfaces, including untracked
files, tests, build/install scripts, SDKs, editor tooling, documentation build
scripts, and owned MCP/intelligence tools. Rust `.rs`; JS/TS `.js`, `.jsx`,
`.mjs`, `.cjs`, `.ts`, `.tsx`, `.mts`, `.cts`; Python `.py`, `.pyi`; every
`.github/workflows/*.yml|yaml` and local `action.yml|yaml` are explicit inputs.
The scanner sees a byte-identical private snapshot. `.mjs/.cjs` are copied
with an additional `.js` suffix, `.mts/.cts` with `.ts`, and `.pyi` with `.py`,
so extension inference cannot silently omit them; evidence maps every scan
path back to its original path and SHA. This does not claim analysis of
embedded JavaScript in Astro/Vue/Svelte/HTML templates, generated Rust macro
expansions, native dependencies, or other languages.

The only submodule boundaries are the exact four declared unconflicted
mode-160000 gitlinks, with their revisions retained. The generated
`.github/workflows/harness.yml` is the one workflow whose checkout is not
recursive: it initializes only the private `.harness` over a read-only deploy
key and sets and unsets that key's ssh URL rewrite. The workflow validator
exempts that file by exact name from those two rules only. Vendored Rust source is
excluded only after the real existing Rust vendor validator succeeds. Known
untracked dependency/cache/generated directories are enumerated in the
runner and receipt; any tracked source beneath such a generated boundary is
fatal. No generic `dist`/`build` exclusion hides new authored projects, and no
`.gitignore`, `.semgrepignore`, inline `nosem`, zizmor ignore comment or local
zizmor configuration can suppress findings. Symlink source boundaries fail
rather than following files outside the source tree. Separate cargo-deny,
OSV, source-surface review, provenance and license gates remain mandatory.

Scanners inherit a minimal credential-free environment, private HOME/TMPDIR,
local rules only, disabled version checks and metric environment settings;
zizmor is explicitly offline. Semgrep runs `semgrep-core` installed as
`osemgrep`, whose argv[0] selects the native OCaml CLI, with `--experimental`
(the default maturity would exec a `pysemgrep` from PATH), `--oss-only` and
`--metrics=off`. On Linux its private `libs/` directory is placed in
`LD_LIBRARY_PATH` so glibc cannot prefer the wheel's leftover build-host
RUNPATH; on Darwin `@executable_path/libs` is already the first search path.
Setup rejects any extra, missing or nonregular bundled library. Scanners run
in owned bounded process groups, with raw stdout/stderr retained and group
children killed/reaped. The runner
is not an operating-system network sandbox: stronger network-denial policy
can wrap it externally. No scanner is invoked in its cloud/CI-login mode.

Opengrep and Semgrep must report the exact requested scanned-path set, no
skipped source, no parse/config/timeout errors, known rule IDs and matching
version. Semgrep runs with `--verbose` so it emits its skipped/errored-target
list, which must be present and empty; Opengrep's absent list is accepted as
before. Semgrep CE omits `is_ignored` when not logged in, so suppression is
prevented by the validated `--disable-nosem` invocation rather than observed
per finding. Zizmor runs once per explicit workflow/action input with strict
collection; each
successful SARIF invocation is parsed independently. Zizmor's SARIF mode
exits zero even when findings exist: the adapter inspects actual results
rather than laundering that exit into PASS. Every finding severity, including
informational audit results, blocks unless individually reviewed as a false
positive. A scanner failure remains INCOMPLETE and nonzero even when other
lanes finish; raw reports and findings remain available.

### Evidence, findings and limitations

`WORK/evidence.json` follows `security/sast/evidence.schema.json` and binds
source commit/tree plus exact working-tree inventory (not a clean-checkout
attestation), all rule/config/runner/license/schema inputs, pinned platform
and tool hashes, real argv/cwd/exit values, report/log hashes, source snapshots,
and normalized findings. Artifact references are relative to WORK; transfer
validation requires the current source/input bytes and matching commit/tree,
not the original absolute tool/work paths. Unknown/duplicate/missing analyses,
extra commands/artifact bindings, changed source or rule inputs, suppressed
results and stale findings fail. A receipt is evidence from a trusted runner,
not a cryptographic signature proving execution by an untrusted uploader;
the common receipt layer must bind its trusted execution provenance.

The checked-in disposition ledger starts empty. A review records exactly
`fingerprint`, `language`, `status: false-positive`, `reviewer`, substantive
`rationale`, `reviewed` and `expires` dates (maximum 92 days). The fingerprint
binds rule, original path, entire source-file SHA, line, message, severity and
language. Review a concrete finding, never a wildcard rule or historical
baseline. Changed/vanished findings, unknown languages, duplicate reviews,
future/expired reviews, short rationales and accepted-risk blanket waivers
fail. Each of the four mandatory lanes validates its own exact review set;
all-mode validates every review. Reviewed findings remain visible. Do not
populate the ledger merely to obtain green output.

Opengrep and Semgrep provide syntactic/semantic pattern matching. This runner
enables Opengrep's intra-file interprocedural taint analysis for JS/TS and
Python (three upstream Apollo rules are taint-mode). Semgrep CE offers only
intraprocedural analysis without its proprietary engine; all four current Rust
rules (three local, one Trail of Bits) are search-mode patterns, so the Rust
lane loses no configured taint behavior, but future Rust taint rules would not
be interprocedural. None of this is CodeQL's database/query model or
whole-program cross-file dataflow analysis. Local audit rules are primarily
sink/pattern checks, not
complete taint specifications. Dynamic dispatch, framework models, aliasing,
macros, reflection, sanitizers and flows across files can cause false
positives or misses. Zizmor offline mode intentionally omits online audits
such as live known-vulnerable-action lookups, impostor-commit checks and
ref-confusion checks; the separate dependency/advisory gates are not replaced.
No clean result proves absence of vulnerabilities or universal real-world
validation.

Preparation authenticated downloads and inspected primary code/licenses, but
ran no scanner, build, unit regression or engine regression. Main must run
the listed adapter and real-engine regressions, every language scan and final
aggregation after integrating the guarded proposals; no current SAST PASS
or Semgrep parser success is asserted by this documentation.

Primary sources:
- https://github.com/opengrep/opengrep/releases/tag/v1.30.2
- https://github.com/opengrep/opengrep/blob/v1.30.2/LICENSE
- https://github.com/opengrep/opengrep/blob/v1.30.2/OPENGREP.md
- https://github.com/semgrep/semgrep/releases/tag/v1.180.0
- https://github.com/semgrep/semgrep/blob/v1.180.0/LICENSE
- https://github.com/semgrep/semgrep/blob/v1.180.0/COPYRIGHT
- https://github.com/semgrep/semgrep/blob/v1.180.0/languages/rust/tree-sitter/semgrep-rust/fyi/versions
- https://pypi.org/project/semgrep/1.180.0/#files
- https://github.com/zizmorcore/zizmor/releases/tag/v1.30.1
- https://github.com/zizmorcore/zizmor/blob/v1.30.1/LICENSE
- https://github.com/zizmorcore/zizmor/blob/v1.30.1/docs/usage.md
- https://github.com/trailofbits/semgrep-rules/tree/31390b3a99c04c81522d1b37c8d1900aa2dd4094
