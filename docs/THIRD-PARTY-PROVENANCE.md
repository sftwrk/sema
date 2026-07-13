# Third-party algorithm provenance

This record is technical provenance, not legal advice or legal clearance.

## Acklam inverse-Normal coefficient table

- Component: the `PPF_A`, `PPF_B`, `PPF_C`, and `PPF_D` coefficient tables in
  `crates/sema-math/src/distributions.rs`.
- Author/source: Peter J. Acklam, *An algorithm for computing the inverse normal
  cumulative distribution function* (2003), archived at
  <https://web.archive.org/web/20151030215612/http://home.online.no/~pjacklam/notes/invnorm/>.
- Permission reported by the original page and independently quoted by
  Psychometrica: “Use them as you wish, for whatever purpose.”
- Secondary corroboration:
  <https://www.psychometrica.de/norming/doc/de/psychometrica/norming/NormalDistribution.html>
  and <https://stackedboxes.org/2017/05/01/acklams-normal-quantile-function/>.
- Sema use: coefficient constants only. Domain validation, local median series,
  stable log-tail evaluation, bounded residual refinement, Mills inversion,
  affine scaling, failure policy, and tests are Sema implementations.
- Release disposition: provenance is recorded, but an authorized legal reviewer
  must approve proprietary redistribution before a public release. Until then,
  this remains a release blocker rather than an inferred clearance.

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
     `scripts/validate_non_rust_licenses.py --template`; the validator only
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
