# Sema release security evidence

Run `bash scripts/security-release-gate.sh` from the repository root. The gate
checks the exact 11-lock inventory, reviewed source surfaces, Rust policy,
non-Rust provenance/licenses, and offline OSV databases. It fails closed.

As of 2026-07-16, cargo-deny passes all three Rust graphs and OSV reports no
unignored findings in all 11 locks. The full non-Rust audit has zero
review-debt occurrences across 607 exact dependency occurrences:

- All 64 wheel-backed Python release identities are now `approved`: 32 bind a
  cached wheel by its verified hash, 10 bind the exact immutable locked URL,
  and 22 bind a freshly fetched wheel by its lock SHA-256. Their evidence is
  the SHA-256 of the primary license artifact (`LICENSE*`/`COPYING*` under
  `*.dist-info/`, else `METADATA` when it declares license fields), with RECORD,
  package identity, reviewer, and expiry verified per row.
- All 28 MPL/LGPL occurrences now carry individual scoped decisions in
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

Two exact, time-bounded advisory exceptions are shared by cargo-deny and OSV
and recorded in `security/advisory-exceptions.tsv`: the unmaintained `paste`
build dependency must be revisited by 2026-10-11; `setuptools 81.0.0`, which
PyTorch 2.12.1 constrains below the fixed major version in non-bundled
oracle/optional-model environments, must be revisited by 2026-08-16. The gate
applies the OSV configuration to every lock, prints its UTC review date, and
rejects duplicate, altered, or expired exceptions.

These files provide technical evidence only, not legal advice or clearance.
