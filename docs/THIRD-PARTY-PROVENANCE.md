# Third-party algorithm provenance

This record is technical provenance, not legal advice or legal clearance.

## Normal inverse-CDF seed: statrs and Boost.Math

- Component: `statrs::function::erf::erfc_inv`, used only to seed the
  representable-probability branches of `normal_ppf`/`normal_logppf` in
  `crates/sema-math/src/distributions.rs`. The former `PPF_A/B/C/D` coefficient
  tables, `PPF_LOW` threshold, and coefficient-only Horner helper are removed.
- Exact dependency: `statrs =0.19.1`, default features disabled, `std` enabled.
  Its nonoptional dependencies are `approx`, `num-traits` (with `libm`), and
  `thiserror`; optional `nalgebra`, `rand`, and `kdtree` are not enabled by this
  dependency declaration. The resolved release graph is separately audited.
- Primary release source:
  <https://static.crates.io/crates/statrs/statrs-0.19.1.crate>, SHA-256
  `c1837f9a1bd13dabbdbb04489c39451482d3cdd35a6e1a0d0f3570dea2b8c8be`, matched
  against <https://index.crates.io/st/at/statrs>. The archive records revision
  `4775e876d0d6d1c46ef4dada162fc001a7ebea0e`.
- Inspected source: the complete release `src/function/erf.rs`, its polynomial
  evaluator `src/function/evaluate.rs`, normalized manifest, and `LICENSE.md`.
  The release license grants MIT terms, Copyright (c) 2016 Michael Ma.
- The inverse-error-function rational coefficient tables and branch formulas
  match John Maddock's Boost.Math implementation, whose actual source carries
  a separate BSL-1.0 notice, not an MIT grant:
  <https://github.com/boostorg/math/blob/boost-1.85.0/include/boost/math/special_functions/detail/erf_inv.hpp>.
  Original notice: (C) Copyright John Maddock 2006. The full Boost license is
  <https://github.com/boostorg/boost/blob/boost-1.85.0/LICENSE_1_0.txt>.
  The package-level MIT declaration is not used to erase those upstream rights.
- Complete MIT and Boost notices/license texts are retained together in
  [`crates/sema-math/THIRD-PARTY-NOTICES.txt`](../crates/sema-math/THIRD-PARTY-NOTICES.txt).
  Distributions containing the implementation must carry these notices with
  their other third-party notices; Cargo metadata/SBOM license identifiers alone
  do not reproduce the full text. First-party proprietary terms do not override
  the identified upstream grants.
- Numerical integration: lower probabilities use `-sqrt(2)*erfc_inv(2*p)`;
  upper probabilities use `sqrt(2)*erfc_inv(2*(1-p))`. The small tail is supplied
  directly, never as `erf_inv(2*p-1)`. Sema's local near-median inverse series,
  domain checks, bounded direct-log-tail refinement, below-subnormal Mills
  inversion, affine scaling, failure policy, and existing tests remain intact.
- Qualification: the licensed-seed cutover requires fresh execution of the
  unchanged pinned Normal oracle and unit/boundary suites on the integrated
  candidate. Source/license inspection is not numerical qualification, a
  security-gate waiver, or a claim of lawyer review. Earlier seed results do
  not qualify the replacement.

## Manifest-only Rust dependency migrations

`security/rust-vendor.json` records the exact registry archive URL/SHA-256,
complete original and modified file hashes, original manifest, upstream license
expression and unchanged license files for eleven narrowly scoped crates:
the GEMM 0.19.0 family, pulp 0.22.3, Metal 0.27.0/0.29.0 and tokenizers 0.23.2.
Only each normalized `Cargo.toml` changes: the crate-facing dependency name
`paste` aliases maintained `pastey =0.2.3`. Source code, public APIs and complete
upstream notices remain unchanged. `Cargo.toml.orig` and upstream Cargo.lock
files are preserved as historical archive content, not active Sema resolutions.
The workspace lock and the two native-binding locks remain authoritative.

This migration follows pastey's documented dependency-alias migration:
<https://docs.rs/crate/pastey/0.2.3/source/README.md>.
`macro_rules_attribute` and its proc-macro use the upstream 0.2.3 release.
No package is relabeled as an upstream patched release, no scanner advisory is
ignored, and no model capability is removed. Registry `paste` must be absent
from the resolved graph. Build and real-consumer qualification remain required;
metadata resolution alone does not establish macro expansion compatibility.

`scripts/validate_rust_vendor.py` validates the complete source trees and exact
manifest-only transformation, includes these path dependencies in third-party
attribution, and rejects unclassified local dependencies. The security gate
excludes archival vendor lockfiles only after this validation. The release
SBOM identifies modified third-party sources by their tree hashes and preserves
the upstream archive identity rather than treating `source = None` as Sema
ownership. Original archives are authenticated during import; the offline gate
authenticates the reviewed ledger and source trees, not a new network fetch.

The two Rust-backed Python sdists (`sema-lang`, `sema-lang-native`) carry the
vendored trees under `vendor/` because maturin neither packages
`[patch.crates-io]` targets nor rewrites their paths.
`packaging/pypi/validate_packages.sh` builds each sdist from a temporary copy
laid out like the sdist itself. It never builds them from the repository tree.
The staged sema-py manifest patches `../vendor/`, matching maturin's flattened
layout. Archive members under `vendor/` must equal the ledger's file digests
exactly. Upstream `.github/` and `.gitignore` files are not build inputs and do
not ship. After extraction, the gate runs `cargo metadata --offline --locked
--all-features` on the extracted manifest. Every ledger crate in that graph
must resolve to its path tree inside the extracted sdist, and `paste` must be
absent. A repository-level Cargo config is deliberately not used: extracted
sdists would ignore it and silently resolve the unpatched registry crates.

## Python dependency license evidence collection

- Component: the per-release evidence rows in
  `security/python-license-evidence.tsv` and the scoped copyleft decisions in
  `security/copyleft-obligations.tsv`, both enforced by
  `scripts/validate_non_rust_licenses.py`.
- Method: `scripts/collect_python_license_evidence.py` (stdlib-only; offline by
  default, network only under the explicit `--fetch-missing` opt-in)
  authenticates a package release against the exact artifact pinned in the
  reviewed uv lock, then hashes the release's primary license artifact:
  1. Locate the unpacked wheel in the local uv cache (`$UV_CACHE_DIR`, else
     `~/.cache/uv/wheels-v5`) and bind it to the lock. The strongest binding is
     preferred and recorded per row: `primary-artifact-hash-verified` when the
     uv cache revision record embeds the download SHA-256 uv verified and it
     equals the locked artifact hash; `primary-artifact-url-locked` when the
     revision record embeds the exact locked artifact URL (pythonhosted URLs
     are immutable and content-addressed, and the lock pins URL and SHA-256
     for the same artifact).
  2. With `--fetch-missing`, rows the cache cannot authenticate are completed
     by downloading exact locked artifacts into `target/tmp/wheel-evidence/`
     from their lockfile-recorded URLs only — no version drift, no substitute
     artifacts, no index resolution. Downloads are preflighted and streamed
     against a byte ceiling, and the received bytes' SHA-256 must equal the
     lock hash BEFORE anything is extracted; a mismatch destroys the partial
     file and fails collection (never a downgrade). Locked wheels are tried in
     deterministic sorted order; only the single `*.dist-info/` tree is
     extracted (validated member paths, no symlinks, bounded sizes), a wheel
     without a license member is a per-wheel miss while every integrity
     failure (lock-hash, METADATA identity, RECORD) stays fatal. The achieved
     wheel binding is recorded as `primary-artifact-fetch-verified` with source
     `locked-artifact:<file>@sha256=<lock hash>!<member>`; the validator
     re-checks that embedded hash against the lock on every run.
  3. Select the primary license artifact deterministically: the root-most
     `LICENSE*`/`LICENCE*`/`COPYING*` member of the `*.dist-info` tree
     (PEP 639 `licenses/` included); when a wheel ships none, `METADATA` is
     used only if it declares `License`/`License-Expression` or a license
     classifier. Verify the chosen artifact against its `RECORD` entry
     (SHA-256 and size, CSV-quoted paths included) and verify `METADATA`
     `Name`/`Version` against the locked identity.
  4. `sentencepiece 0.2.1` is the one release whose wheels ship neither: all 8
     locked wheels were fetch-verified and provably contain no license member
     or metadata declaration. For the releases allowlisted in
     `SDIST_FALLBACK_RELEASES` (only sentencepiece 0.2.1 today), fetch mode
     escalates to the locked sdist: its lock hash must equal the digest PyPI publishes
     for the same filename (re-confirmed and recorded in the review note), the
     downloaded bytes must hash to it before the tar is opened in memory, and
     the root-most license member is recorded as the distinct
     `primary-sdist-license-fetch-verified` kind with an explicit
     `wheel-absent-sdist-present` note after `PKG-INFO` name/version
     verification. The recorded sdist `LICENSE` bytes hash-equal the
     upstream-tag `LICENSE` this row previously cited. The row's review status
     is technically approved as exact package-release license evidence, while
     the installed wheel's missing notice remains explicit as
     `required-if-redistributed`; the sdist evidence does not repair the wheel,
     and a release surface that redistributes the wheel lock fails validation.
  5. Regenerate `security/non-rust-licenses.tsv` with
     `scripts/validate_non_rust_licenses.py --template --reviewer "$REVIEWER" --reviewed "$REVIEWED" --review-by "$REVIEW_BY"`; the validator only
     derives `approved` for an allowlisted expression backed by an
     authenticated evidence row whose named artifact is one of the locked
     artifacts. Wheel and sdist fetch kinds are suffix-separated, only the exact
     allowlisted package release may use the sdist kind, and the embedded
     `@sha256=` must equal the lock hash. Missing hashes, reviewers, expiries,
     malformed bindings, wrong artifact kinds, and unlocked artifacts fail.
- Reproducibility: every recorded license hash is falsifiable offline-first —
  re-download the pinned artifact, verify its lock SHA-256, and re-hash the
  named member. Previously authenticated rows are never silently downgraded: a
  vanished uv-cache artifact is a hard collection error, offline runs keep
  fetch-verified rows verbatim (reproducing them requires the network), and
  `--fetch-missing` runs must reproduce them or fail. Reviewer stamps refresh
  only when a row's evidence bytes or expiry window change, so re-verification
  never rewrites an earlier reviewer's attribution.
- Vanished cache recovery is separately opt-in: add `--recover-cached` to
  `--fetch-missing` and provide `--recovery-output /path/to/candidate.json`.
  The collector downloads only the original `uv-cache:` wheel, checks its
  locked SHA-256, exact METADATA identity, original primary member, RECORD and
  original license digest. An alternate wheel, changed member or bytes is a
  fatal error. The old evidence source/kind/hash remain intact; this does not
  recreate UV cache authentication.
- A canonical JSON `recovery-v1` suffix binds the original full 12-column row
  by its canonical JSON SHA-256, exact locked-artifact source and explicit
  `historical-uv-binding-retained` declaration. The separate JSON sidecar
  stores that complete prior row, including its original reviewer/dates/note.
  Validate with `--recovery-evidence /path/to/candidate.json`; after review,
  retain it as `security/python-license-recovery.json` alongside the admitted
  TSV. Repeat recovery takes the previous sidecar through `--recovery-evidence`
  and writes a distinct candidate; it never appends a second attestation.
  Identical evidence with unchanged expiry preserves the old reviewer/dates.
  Neither output is emitted until all identities authenticate successfully.
- Explicit template inputs attest a completed review, not an automatic
  extension: dates must be canonical UTC dates with
  `reviewed <= today <= review_by` and a nonnegative window of at most 92 days.
  The reviewer/date/deadline are logged to stderr; TSV owner remains `security`.
  Do not renew evidence or scoped copyleft decisions until actual review.
- Copyleft scope: `security/copyleft-obligations.tsv` holds one decision per
  MPL/LGPL row (no blanket allowance) pinning the license expression, the
  obligation class (MPL-2.0 file-level or LGPL-3.0 relink), applicability
  `not-redistributed-in-release-artifacts`, reviewer, and expiry. The named
  machine check is re-verified on every validator run: the row's lock must be
  in `license-release-surfaces.toml`'s `github-cargo-dist` `excluded_locks`,
  and a decision conflicts fatally with any surface that redistributes that
  lock.
- Release disposition: these rows are technical evidence and scoped
  obligation reviews, not legal clearance; redistribution of any covered
  graph still requires an authorized legal decision, and the affected rows
  fail closed the moment the machine-checked exclusion stops holding.

## Private local SAST toolchain (not release payload)

`security/sast/tools.lock.json` is the authoritative primary-artifact identity
inventory for Semgrep Community Edition 1.180.0 (Rust lane; LGPL-2.1), Opengrep
1.30.2 (JS/TS and Python lanes; LGPL-2.1), zizmor 1.30.1 (MIT), and the exact
Trail of Bits public rule snapshot
`31390b3a99c04c81522d1b37c8d1900aa2dd4094` (AGPL-3.0-only rules). Opengrep and
zizmor release assets for Darwin/Linux arm64/x86_64 were downloaded from the
corresponding primary GitHub releases and matched their published API SHA-256
digests. Semgrep has no GitHub release binaries; its four matching PyPI wheels
(`macosx_11_0_arm64`, `macosx_10_14_x86_64`, `manylinux_2_34_aarch64`,
`manylinux_2_34_x86_64`) matched PyPI SHA-256 digests, their RECORD digests,
and PyPI publish attestations from `semgrep/semgrep-proprietary`
`pro-release.yml`. Embedded `OSS/` source paths in the sampled Darwin arm64 and
Linux x86_64 executables all resolve to files, or lexer/parser/ATD generators,
in public tag `v1.180.0` (`a35fe8306115b3e55274969098cc46f8451d6b4d`); that is
consistency evidence, not a reproducible build. Only `semgrep-core` and its
complete bundled `libs/` set are installed; the wheel's Python CLI graph is not.
Source archives and the primary license documents were also fetched and hashed.
Artifact availability and source/license inspection are not scanner execution
or software qualification.

Semgrep's tag `LICENSE` is byte-identical to Opengrep's LGPL-2.1 text;
`COPYRIGHT` and engine headers state version 2.1, while Python package metadata
declares `LGPL-2.1-or-later`. Linux wheels omit the license file, and no wheel
carries notices for its bundled shared libraries; those components are
identified by member name and SHA-256 only.

Only the rule YAML files enumerated by the lock become active: all 32 files
(34 rules) beneath upstream `rs`, `javascript`, and `python`. Upstream's
README explicitly excludes sidecar examples from a blanket AGPL assertion;
those examples are not copied into active rules. Eleven original local rules
in `security/sast/local-rules.json` are separately MIT-licensed by
`security/sast/licenses/local-rules-LICENSE`, without changing the proprietary
Sema implementation license. Their version and exact hash are in the lock.
The public upstream rule snapshot's last observed commit is 2025-11-12;
there is no assertion that it is a comprehensive or continuously updated
vulnerability database. Review and exercise upgrades explicitly.

Full primary license texts are in `security/sast/licenses`. Private setup
retains unmodified primary source/notice archives and the exact rule archive
beside installed tools. These tools/rules are development-only standalone
process inputs, not linked into or distributed in Sema release artifacts.
Do not redistribute the tool cache, binary bundles, active AGPL rule pack,
or scanner dependency tree under Sema's proprietary terms. A publication
of those artifacts requires its own complete corresponding-source, notices,
and applicable LGPL/AGPL/transitive-license obligations review; the primary
project license copies alone do not certify all binary redistribution terms.
No generic AGPL/LGPL release-policy exception is introduced.

Primary sources and exact local/CI commands, inventory boundaries, rule
scope, evidence validation, finding dispositions and differences from CodeQL
are documented in `security/README.md`. CodeQL's MIT queries did not establish
permission to use its distributed CLI in private CI; no CodeQL was downloaded
or scanned during preparation. The openly licensed replacement makes no
CodeQL-equivalence claim and does not replace dependency/advisory or license
validation gates.
