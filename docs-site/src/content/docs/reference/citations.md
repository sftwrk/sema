---
title: "Citations & Sources"
description: "Where every Sema construct comes from: the originating publication behind each language pattern, every external work the specification cites, and what the internal design digest keys refer to."
sidebar:
  order: 45
---
This index covers Markdown publication links in docs/LANGUAGE.md, not every URL embedded in source code. Producer source ledgers remain separate scientific evidence.

**External publications.** The originating work for a pattern Sema makes native, plus the
empirical studies behind individual design decisions. Each is linked inline in the spec and
listed again here, by DOI or publisher/preprint page.

**Design digest keys.** Citations shaped like `05 §4.4` or `12 §2.3` point at the research
digests written during the design phase. Exact source links retain their document and
section anchors in the repository; the digest summaries below provide orientation,
not substitute evidence.

## Origins of the patterns

Sema does not invent the mechanisms it makes native — it moves published, well-understood
patterns from libraries and harnesses into language semantics, and makes them enforceable at
compile time. This table is generated from the canonical list in `docs/BRIEF.md` §1.1.

| Pattern Sema makes native | Origin |
|---|---|
| Contracts as pre/postconditions and invariants (`require`/`ensure`/`invariant`) | Meyer, *Applying 'design by contract'*, IEEE Computer 25(10), 1992 — [doi:10.1109/2.161279](https://doi.org/10.1109/2.161279) |
| Contract enforcement across higher-order boundaries, with blame | Findler & Felleisen, *Contracts for higher-order functions*, ICFP 2002 — [doi:10.1145/583852.581484](https://doi.org/10.1145/583852.581484); blame correctness: Dimoulas et al., POPL 2011 — [doi:10.1145/1926385.1926410](https://doi.org/10.1145/1926385.1926410) |
| Refinement predicates in types, SMT-discharged | Freeman & Pfenning, *Refinement types for ML*, PLDI 1991 — [doi:10.1145/113445.113468](https://doi.org/10.1145/113445.113468); Rondon et al., *Liquid types*, PLDI 2008 — [doi:10.1145/1375581.1375602](https://doi.org/10.1145/1375581.1375602) |
| Mixing static proof with runtime checking on one lattice | Siek & Taha, *Gradual typing for functional languages*, Scheme Workshop 2006 — [PDF](https://jsiek.github.io/home/siek06gradual.pdf); Bader, Aldrich & Tanter, *Gradual program verification*, VMCAI 2018 — [doi:10.1007/978-3-319-73721-8_2](https://doi.org/10.1007/978-3-319-73721-8_2) |
| Typed holes for incomplete programs (`todo`) | Omar et al., *Hazelnut*, POPL 2017 — [doi:10.1145/3009837.3009900](https://doi.org/10.1145/3009837.3009900) |
| Effects as algebraic operations; `policy` as a handler stack | Plotkin & Power, *Algebraic operations and generic effects*, 2003 — [doi:10.1023/A:1023064908962](https://doi.org/10.1023/A:1023064908962); Plotkin & Pretnar, *Handlers of algebraic effects*, ESOP 2009 — [doi:10.1007/978-3-642-00590-9_7](https://doi.org/10.1007/978-3-642-00590-9_7) (rejected alternative: monad-transformer stacks, Liang, Hudak & Jones, POPL 1995 — [doi:10.1145/199448.199528](https://doi.org/10.1145/199448.199528)) |
| Unforgeable capabilities; attenuation-only delegation | Dennis & Van Horn, *Programming semantics for multiprogrammed computations*, CACM 9(3), 1966 — [doi:10.1145/365230.365252](https://doi.org/10.1145/365230.365252); Miller, *Robust Composition*, PhD thesis, 2006 — [PDF](https://papers.agoric.com/assets/pdf/papers/robust-composition.pdf) |
| Least privilege as a design rule for `policy` | Saltzer & Schroeder, *The protection of information in computer systems*, Proc. IEEE 63(9), 1975 — [doi:10.1109/PROC.1975.9939](https://doi.org/10.1109/PROC.1975.9939) |
| `untrusted` labels and taint that cannot be laundered | Denning, *A lattice model of secure information flow*, CACM 19(5), 1976 — [doi:10.1145/360051.360056](https://doi.org/10.1145/360051.360056) |
| Session-typed multi-turn protocols (`protocol`) | Honda, *Types for dyadic interaction*, CONCUR 1993 — [doi:10.1007/3-540-57208-2_35](https://doi.org/10.1007/3-540-57208-2_35); Honda, Yoshida & Carbone, *Multiparty asynchronous session types*, POPL 2008 — [doi:10.1145/1328438.1328472](https://doi.org/10.1145/1328438.1328472) (journal version: JACM 63(1), 2016 — [doi:10.1145/2827695](https://dl.acm.org/doi/10.1145/2827695)) |
| Hash-chained, append-only execution journal | Haber & Stornetta, *How to time-stamp a digital document*, J. Cryptology 3(2), 1991 — [doi:10.1007/BF00196791](https://doi.org/10.1007/BF00196791); hash trees: Merkle, *A certified digital signature*, CRYPTO 1989 (LNCS 435) — [doi:10.1007/0-387-34805-0_21](https://doi.org/10.1007/0-387-34805-0_21) |
| Content-addressed, reproducible build artifacts | Dolstra, de Jonge & Visser, *Nix: a safe and policy-free system for software deployment*, LISA 2004 — [USENIX](https://www.usenix.org/legacy/publications/library/proceedings/lisa04/tech/dolstra.html) |
| Supervision trees, restart intensity, let-it-crash | Armstrong, *Making reliable distributed systems in the presence of software errors*, PhD thesis, 2003 — [PDF](https://erlang.org/download/armstrong_thesis_2003.pdf) |
| Graded truth values (`Sim`, `statistical(α)`) — and why they are not `bool` | Zadeh, *Fuzzy sets*, Information and Control 8(3), 1965 — [doi:10.1016/S0019-9958(65)90241-X](https://doi.org/10.1016/S0019-9958%2865%2990241-X) |
| Score propagation as a semiring (deferred to a research track) | Green, Karvounarakis & Tannen, *Provenance semirings*, PODS 2007 — [doi:10.1145/1265530.1265535](https://doi.org/10.1145/1265530.1265535) |
| Distribution-free thresholds and calibration certificates | Vovk, Gammerman & Shafer, *Algorithmic Learning in a Random World*, 2005 — [doi:10.1007/b106715](https://doi.org/10.1007/b106715); split conformal: Papadopoulos et al., ECML 2002 — [doi:10.1007/3-540-36755-1_29](https://doi.org/10.1007/3-540-36755-1_29); risk control: [arXiv:2208.02814](https://arxiv.org/abs/2208.02814), [arXiv:2110.01052](https://arxiv.org/abs/2110.01052) |
| Embeddings as comparable values (`~=`) | Mikolov et al., *Efficient estimation of word representations in vector space*, 2013 — [arXiv:1301.3781](https://arxiv.org/abs/1301.3781); Reimers & Gurevych, *Sentence-BERT*, EMNLP-IJCNLP 2019 — [doi:10.18653/v1/D19-1410](https://doi.org/10.18653/v1/D19-1410) |
| `monitor`'s distribution comparison kernels | Gretton et al., *A kernel two-sample test*, JMLR 13, 2012 — [JMLR](https://www.jmlr.org/papers/v13/gretton12a.html); Fréchet-distance generative evaluation: Heusel et al., NeurIPS 2017 — [arXiv:1706.08500](https://arxiv.org/abs/1706.08500) |
| Grammar-constrained emission in `simulate`/`decode` | Geng et al., *Grammar-constrained decoding for structured NLP tasks without finetuning*, EMNLP 2023 — [doi:10.18653/v1/2023.emnlp-main.674](https://doi.org/10.18653/v1/2023.emnlp-main.674) |
| Budgeted repair from execution feedback (`heal`, repair ladder) | Chen et al., *Teaching large language models to self-debug*, ICLR 2024 — [arXiv:2304.05128](https://arxiv.org/abs/2304.05128); Madaan et al., *Self-Refine*, NeurIPS 2023 — [arXiv:2303.17651](https://arxiv.org/abs/2303.17651) |
| Symbolic algebra inside `equation` | computer-algebra manipulation as in Meurer et al., *SymPy: symbolic computing in Python*, PeerJ CS 3:e103, 2017 — [doi:10.7717/peerj-cs.103](https://doi.org/10.7717/peerj-cs.103) |
| `monitor` (the keyword) vs. the concurrency construct of the same name | Hoare, *Monitors: an operating system structuring concept*, CACM 17(10), 1974 — [doi:10.1145/355620.361161](https://doi.org/10.1145/355620.361161) |

## External works cited in the specification

Every external work `docs/LANGUAGE.md` links, deduplicated — 58 in total. Entry text is
the label the spec uses at the citation site, so some are bare preprint ids; the section list says
where each one is used.

- [arXiv:1810.09538](https://arxiv.org/abs/1810.09538) — cited in §3
- [arXiv:2110.01052](https://arxiv.org/abs/2110.01052) — cited in §3
- [arXiv:2208.02814](https://arxiv.org/abs/2208.02814) — cited in §3
- [arXiv:2304.04812](https://arxiv.org/abs/2304.04812) — cited in §3, §9
- [arXiv:2305.01210](https://arxiv.org/abs/2305.01210) — cited in §5, §8
- [arXiv:2306.03081](https://arxiv.org/abs/2306.03081) — cited in §5
- [arXiv:2308.09895](https://arxiv.org/abs/2308.09895) — cited in §2, §5
- [arXiv:2310.01798](https://arxiv.org/abs/2310.01798) — cited in §5, §8
- [arXiv:2404.10774](https://arxiv.org/abs/2404.10774) — cited in §5
- [arXiv:2405.08965](https://arxiv.org/abs/2405.08965) — cited in §5, §8
- [arXiv:2406.12213](https://arxiv.org/abs/2406.12213) — cited in §1
- [arXiv:2406.15927](https://arxiv.org/abs/2406.15927) — cited in §5
- [arXiv:2408.02442](https://arxiv.org/abs/2408.02442) — cited in §9
- [arXiv:2503.18813](https://arxiv.org/abs/2503.18813) — cited in §5, §8
- [arXiv:2505.23643](https://arxiv.org/abs/2505.23643) — cited in §3, §8
- [arXiv:2512.02080](https://arxiv.org/abs/2512.02080) — cited in §5
- [arXiv:2606.19544](https://arxiv.org/html/2606.19544) — cited in §5, §8
- [Bader/Aldrich/Tanter VMCAI 2018](http://www.cs.cmu.edu/~aldrich/papers/vmcai2018-gradual-verification.pdf) — cited in §3
- [Capturing Types, TOPLAS 2023](https://se.cs.uni-tuebingen.de/publications/boruch2023capturing.pdf) — cited in §3
- [Cedar](https://www.cedarpolicy.com/) — cited in §5
- [Chen et al. 2024](https://arxiv.org/abs/2304.05128) — cited in §5
- [Codon](https://github.com/exaloop/codon) — cited in §2
- [CRANE](https://arxiv.org/abs/2502.09061) — cited in §4
- [Dimoulas POPL 2011](https://www2.ccs.neu.edu/racket/pubs/popl11-dfff.pdf) — cited in §5
- [Edition Guide](https://doc.rust-lang.org/edition-guide/editions/) — cited in §2
- [Findler & Felleisen 2002](https://doi.org/10.1145/583852.581484) — cited in §1, §5, §8
- [Foundation Models](https://developer.apple.com/documentation/FoundationModels/generating-swift-data-structures-with-guided-generation) — cited in §5
- [Freeman & Pfenning 1991](https://doi.org/10.1145/113445.113468) — cited in §5
- [FSE 2014](https://homes.cs.washington.edu/~rjust/publ/mutants_real_faults_fse_2014.pdf) — cited in §5
- [Geng et al. 2023](https://doi.org/10.18653/v1/2023.emnlp-main.674) — cited in §5
- [Gradual C0, POPL 2024](https://dl.acm.org/doi/10.1145/3632927) — cited in §3
- [grammar prompting, NeurIPS 2023](https://arxiv.org/abs/2305.19234) — cited in §6
- [Grammar-Aligned Decoding](https://arxiv.org/abs/2405.21047) — cited in §4
- [Hoare 1974](https://doi.org/10.1145/355620.361161) — cited in §5
- [ICFP 2002](https://www2.ccs.neu.edu/racket/pubs/icfp2002-ff.pdf) — cited in §5
- [ICFP 2014](https://dl.acm.org/doi/10.1145/2628136.2628161) — cited in §5
- [ICSE 2025](https://assets.amazon.science/bb/40/22ac44f84f6d8eb625ac9666a00f/formally-verified-cloud-scale-authorization.pdf) — cited in §5
- [JACM 2016](https://dl.acm.org/doi/10.1145/2827695) — cited in §5
- [Leijen, POPL 2017](https://dl.acm.org/doi/10.1145/3009837.3009872) — cited in §3
- [Merrill & Sabharwal, ICLR 2024](https://openreview.net/pdf?id=CDmerQ37Zs) — cited in §4
- [Meta ACH, FSE 2025](https://arxiv.org/html/2501.12862v1) — cited in §5
- [Meyer 1992](https://doi.org/10.1109/2.161279) — cited in §1, §5, §8
- [Meyerovich & Rabkin, OOPSLA 2013](https://dl.acm.org/doi/10.1145/2509136.2509515) — cited in §2
- [Mojo FAQ](https://mojolang.org/docs/faq/) — cited in §2
- [Olausson ICLR'24](https://arxiv.org/abs/2306.09896) — cited in §5, §8
- [Omar et al. 2017](https://doi.org/10.1145/3009837.3009900) — cited in §5
- [OOPSLA 2025](https://dl.acm.org/doi/10.1145/3764068) — cited in §5, §8
- [PEP 617](https://peps.python.org/pep-0617/) — cited in §2
- [PEP 622](https://peps.python.org/pep-0622/) — cited in §2
- [PLDI 2019](https://dl.acm.org/doi/10.1145/3314221.3314642) — cited in §4
- [PLDI 2025](https://arxiv.org/abs/2504.09246) — cited in §5, §8
- [Ramdas et al.](https://arxiv.org/abs/2210.01948) — cited in §5
- [Reimers & Gurevych 2019](https://doi.org/10.18653/v1/D19-1410) — cited in §3
- [Rondon et al. 2008](https://doi.org/10.1145/1375581.1375602) — cited in §5
- [Salsa](https://salsa-rs.github.io/salsa/reference/algorithm.html) — cited in §5
- [SPARK UG §8](https://docs.adacore.com/spark2014-docs/html/ug/en/usage_scenarios.html) — cited in §5
- [SymPy](https://doi.org/10.7717/peerj-cs.103) — cited in §5
- [Zadeh 1965](https://doi.org/10.1016/S0019-9958%2865%2990241-X) — cited in §1, §8

## Design digests

Repo-internal research digests from the design phase — evidence and option analysis behind
the decision records. They are not part of the published documentation; the spec cites them
so each decision is traceable to the analysis that produced it.

### Digest 02

AION — the AI-Native OS as Sema's Target Substrate — repo-internal (`docs/research/`).

### Digest 03

Harness Archaeology — repo-internal (`docs/research/`).

### Digest 04

AI-Native / LLM-Integrated Programming Languages & DSLs: State of the Art — repo-internal (`docs/research/`).

### Digest 05

PL-Theory Foundations & Achievable Guarantees for a Language with Model Oracles — repo-internal (`docs/research/`).

### Digest 06

Implementation Substrate & Model-Execution Stack for the Sema Runtime — repo-internal (`docs/research/`).

### Digest 07

Two-Way Python & TypeScript Interop: The Adoption-Critical Bridge — repo-internal (`docs/research/`).

### Digest 08

Native Policy, Capabilities & Governance: the `policy` keyword and the governed package manager — repo-internal (`docs/research/`).

### Digest 09

The Verification Substrate: `testable`, Contracts, Semantic Validators, Completeness Checking — repo-internal (`docs/research/`).

### Digest 10

Self-Healing Runtime + Distribution Monitoring — repo-internal (`docs/research/`).

### Digest 11

Runtime-Native Semantic Memory — repo-internal (`docs/research/`).

### Digest 12

Surface Syntax, Developer Experience & Toolchain Evidence — repo-internal (`docs/research/`).

## Design documents

The spec also cross-references its sibling design documents. Like the digests, these live in the
repository beside the spec. Exact source links preserve the intended document and anchor;
related reading is not a substitute for a release matrix or producer evidence ledger.

| Repo document (not published) | Related site reading |
|---|---|
| `BRIEF.md` — the requirements the spec implements | the normative rules throughout the [Language Spec](/reference/language-spec/01-design-principles/) |
| `ROADMAP.md` — phase gates and sequencing | [Decision Log](/reference/decision-log/) |
| [SCIENTIFIC-COMPUTING.md](https://github.com/Xpitfire/sema/blob/main/docs/SCIENTIFIC-COMPUTING.md) — release matrix | [Equations & Math](/language/equations/) |
| [PHYSICS.md](https://github.com/Xpitfire/sema/blob/main/docs/PHYSICS.md) — physical engines and limitations | [Physics Engines](/guides/physics/) |
| [RUNTIME.md](https://github.com/Xpitfire/sema/blob/main/docs/RUNTIME.md) — execution boundaries | [Toolchain](/start/toolchain/) |
| [DEBUGGING.md](https://github.com/Xpitfire/sema/blob/main/docs/DEBUGGING.md) — journal and debugging contract | [CLI debugging](/reference/cli/#sema-debug) |
| [INTEROP.md](https://github.com/Xpitfire/sema/blob/main/docs/INTEROP.md) — bridge/foreign authority | [Python Interop](/guides/python-interop/) |
| `FUNDAMENTAL_MATHEMATICAL_OPERATORS.md` — the operator inventory behind `equation` | [Native API: math](/reference/native-api/native-math/) |
