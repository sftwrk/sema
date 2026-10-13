# Sema design canon: what the programming-language design literature says

Status: design research, 2026-10-10. Primary sources on language design, notation
usability, effects, types, capabilities, supervision, LLM-programming DSLs and scientific
DSLs, distilled into principles a reviewer can apply to a Sema construct. §2 (the 22
canon principles) is the review checklist; `docs/REVIEW-2026-10-10.md` applies it and
records the decisions taken. Sema claims in §4 cite file:line as of commit `b2b596c`.

Citation convention: **"p. N"** is the page number printed in the source. **"PDF p. N"** is the page index in the downloaded file, used where the source has no usable printed numbering. Sections are given as §.

---

## 0. Sources

The sources were downloaded and read in full or at the cited chapters; copies are not
committed (copyright). The URL column is the fetched location.

| # | Source | URL actually fetched | Saved file |
|---|---|---|---|
| 1 | C.A.R. Hoare, *Hints on Programming Language Design*, Stanford AIM-224 / CS-73-403, Dec 1973 | https://web.eecs.umich.edu/~bchandra/courses/papers/Hoare_Hints.pdf (alt: http://flint.cs.yale.edu/cs428/doc/HintsPL.pdf) | `hoare-hints-1973.pdf`, `hoare-hints-1973-alt.pdf` |
| 2 | N. Wirth, *On the Design of Programming Languages*, Proc. IFIP 74, 386–393 (reprint pp. 23–30) | https://web.eecs.umich.edu/~bchandra/courses/papers/Wirth_Design.pdf | `wirth-design-1974.pdf` (image-only PDF, OCR'd) |
| 3 | G. L. Steele Jr., *Growing a Language* (OOPSLA'98 keynote; HOSC 1999) | https://www.cs.virginia.edu/~evans/cs655/readings/steele.pdf | `steele-growing-1998.pdf` |
| 4 | P. J. Landin, *The Next 700 Programming Languages*, CACM 9(3):157–166, 1966 | https://www.cs.cmu.edu/~crary/819-f09/Landin66.pdf | `landin-700-1966.pdf` |
| 5 | M. Felleisen, *On the Expressive Power of Programming Languages*, SCP 17:35–75, 1991 | https://www.cs.tufts.edu/comp/150FP/archive/matthias-felleisen/expressive-as-published.pdf and https://www2.ccs.neu.edu/racket/pubs/scp91-felleisen.pdf (a first attempt at https://jgbm.github.io/eecs762f19/papers/felleisen.pdf returned a 730-byte HTML stub and was deleted) | `felleisen-expressive-1991-published.pdf`, `felleisen-expressive-1991.pdf` |
| 6 | McIver & Conway, *Seven Deadly Sins of Introductory Programming Language Design*, SE:E&P'96 | **Not obtained.** IEEE CSDL is paywalled; https://www.researchgate.net/publication/3640776_… returned HTTP 403; a CiteSeerX guess returned 404. **Substitute:** L. McIver, *The Effect of Programming Language on Error Rates of Novice Programmers*, PPIG 2000, pp. 181–192. It restates the 1996 design rules (the positive form of the "sins") and adds empirical data: https://ppig.org/files/2000-PPIG-12th-mciver.pdf | `mciver-errors-ppig2000.pdf` |
| 7 | T.R.G. Green & M. Petre, *Usability Analysis of Visual Programming Environments: a "cognitive dimensions" framework*, JVLC 7:131–174, 1996 (preprint) | https://web.engr.oregonstate.edu/~burnett/CS589and584/CS589-papers/CogDimsPaper.pdf | `green-petre-cogdims-1996.pdf` |
| 8 | A. Stefik & S. Siebert, *An Empirical Investigation into Programming Language Syntax*, ACM TOCE 13(4) Art. 19, 2013 | https://www.vidarholen.net/~vidar/An_Empirical_Investigation_into_Programming_Language_Syntax.pdf | `stefik-siebert-syntax-2013.pdf` |
| 9 | G. Plotkin & M. Pretnar, *Handling Algebraic Effects*, LMCS (ESOP'09 extended) | https://homepages.inf.ed.ac.uk/gdp/publications/handling-algebraic-effects.pdf | `plotkin-pretnar-handlers.pdf` |
| 10 | D. Leijen, *Koka: Programming with Row-polymorphic Effect Types*, MSFP 2014, EPTCS 153:100–126 | https://arxiv.org/pdf/1406.2061 | `leijen-koka-2014.pdf` |
| 11 | P. Wadler, *Monads for functional programming* (Båstad 1995, LNCS 925) | https://homepages.inf.ed.ac.uk/wadler/papers/marktoberdorf/baastad.pdf | `wadler-monads.pdf` |
| 12 | J. Hughes, *Why Functional Programming Matters* (1990 version) | https://www.cs.kent.ac.uk/people/staff/dat/miranda/whyfp90.pdf | `hughes-whyfp.pdf` |
| 13 | R. P. Gabriel, *The Rise of "Worse is Better"* (from *Lisp: Good News, Bad News, How to Win Big*) | https://www.dreamsongs.com/RiseOfWorseIsBetter.html (+ index https://www.dreamsongs.com/WorseIsBetter.html) | `gabriel-worse-is-better.html`, `gabriel-worse-is-better-index.html` |
| 14 | J. Backus, *Can Programming Be Liberated from the von Neumann Style?*, CACM 21(8):613–641, 1978 | https://www.cs.cmu.edu/~crary/819-f09/Backus78.pdf | `backus-1978.pdf` |
| 15 | R. Milner, *A Theory of Type Polymorphism in Programming*, JCSS 17:348–375, 1978 | https://homepages.inf.ed.ac.uk/wadler/papers/papers-we-love/milner-type-polymorphism.pdf | `milner-1978.pdf` |
| 16 | Beurer-Kellner, Fischer, Vechev, *Prompting Is Programming: A Query Language for LLMs* (LMQL), PLDI 2023 / arXiv 2212.06094v3 | https://arxiv.org/pdf/2212.06094 | `lmql-2023.pdf` |
| 17 | Khattab et al., *DSPy: Compiling Declarative Language Model Calls into Self-Improving Pipelines*, arXiv 2310.03714v1 | https://arxiv.org/pdf/2310.03714 | `dspy-2023.pdf` |
| 18 | J. Armstrong, *Making reliable distributed systems in the presence of software errors*, PhD thesis, KTH 2003 | https://erlang.org/download/armstrong_thesis_2003.pdf | `armstrong-thesis-2003.pdf` |
| 18b | Erlang/OTP `supervisor` reference manual (current) | https://www.erlang.org/doc/apps/stdlib/supervisor.html | `erlang-supervisor-doc.html` |
| 19 | M. S. Miller, *Robust Composition: Towards a Unified Approach to Access Control and Concurrency Control*, PhD thesis, JHU 2006 | http://www.erights.org/talks/thesis/markm-thesis.pdf | `miller-robust-composition-2006.pdf` |
| 20 | Ragan-Kelley et al., *Halide: … Parallelism, Locality, and Recomputation in Image Processing Pipelines*, PLDI 2013 | https://people.csail.mit.edu/jrk/halide-pldi13.pdf | `halide-pldi13.pdf` |
| 21 | Hu et al., *Taichi: A Language for High-Performance Computation on Spatially Sparse Data Structures*, ACM TOG 38(6) Art. 201, 2019 | https://yuanming.taichi.graphics/publication/2019-taichi/taichi-lang.pdf | `taichi-2019.pdf` |
| 22 | Modelica Association, *Modelica Language Specification 3.5* (2021) | https://modelica.org/documents/MLS.pdf (+ https://specification.modelica.org/maint/3.5/introduction1.html) | `modelica-spec-3.5.pdf`, `modelica-intro-3.5.html` |
| 23 | Orchard, Liepelt, Eades, *Quantitative Program Reasoning with Graded Modal Types* (Granule), ICFP 2019, PACMPL 3 Art. 110 | https://kar.kent.ac.uk/74450/1/paper.pdf | `orchard-graded-types-2019.pdf` |
| 24 | A. Kennedy, *Formalizing an Extensional Semantics for Units-of-Measure* (WMM'08 slides) | https://www.cis.upenn.edu/~bcpierce/wmm/wmm08/kennedy.pdf | `kennedy-units-wmm08.pdf` |
| 24b | Microsoft, *F# Units of Measure* language reference | https://learn.microsoft.com/en-us/dotnet/fsharp/language-reference/units-of-measure | `fsharp-units-of-measure.html` |

**Fetched but unusable, so deleted:**
- https://scispace.com/pdf/types-for-units-of-measure-theory-and-practice-3jxtwxakaj.pdf (Kennedy, CEFP'09 lecture notes) returned an HTML interstitial.
- https://www.kb.ecei.tohoku.ac.jp/ml2008/slides/kennedy.pdf returned HTML.
- Source 24 substitutes for both.

**Could not obtain:**
- McIver & Conway 1996, *Seven Deadly Sins*. Substituted by McIver PPIG 2000, which lists the 1996 rules verbatim in positive form ("A list of the original 7 rules can be found in McIver and Conway (1996)", p. 182).
- The sin names that circulate secondhand ("less is more", "more is more", "grammatical traps", "hardware dependence", "backwards compatibility", "excessive cleverness", "violation of expectations") were **not** verified against the paper. I do not rely on them below.

Everything else on the minimum list was obtained and read: Landin, Hoare, Wirth, Steele, Felleisen, Green & Petre, Stefik & Siebert, Plotkin & Pretnar, Leijen, Wadler, Hughes, Gabriel, Backus, Milner, two LLM-DSL papers, Armstrong supervision, Miller object capabilities, and three scientific-computing DSLs (Halide, Taichi, Modelica). Long theses were read at the relevant chapters: Armstrong chs. 2, 4–6 and App. B; Miller chs. 3 and 9.

---

## 1. Per-source principles

### 1. Hoare, *Hints on Programming Language Design* (1973)
URL: https://web.eecs.umich.edu/~bchandra/courses/papers/Hoare_Hints.pdf. Printed page = PDF page − 1.

- **The language exists to help with design, documentation and debugging. Readability matters more than writability** (§2, pp. 2–3: "The readability of programs is immeasurably more important than their writeability").
- **Simplicity is the necessary condition for everything else, and orthogonality is only a means to it.** "Without simplicity, even the language designer himself cannot evaluate the consequences of his design decisions" (p. 4). Modularity ("get by with part of the language") and orthogonality (complex integers "because we can") are "excellent means to an end; but as a substitute for simplicity … very questionable" (§3.1, pp. 6–7).
- **Security.** Errors must be caught at compile time or be cheaply detectable at run time, and never produce "machine or implementation dependent effects, which are inexplicable in terms of the language itself" (p. 4). Keep the same checks in production; removing them is like wearing "his lifejacket when training on dry land, but takes it off as soon as he goes to sea" (§3.2, p. 7).
- **Implicit defaults cost readability.** "Abbreviation of writing, achieved by a wealth of default conventions and implicit assumptions" damages readability. "It is very unlikely that the output of a computer will ever be more readable than its input" (§3.5, pp. 11–12). Undeclared-variable defaults "encourage sloppy program design" (§11, p. 25).
- **Use a restrictive, context-free grammar that a human can diagnose.** Features that silently repair structure are "syntactic rat poison". Landin's term, quoted for the labelled `END` (§5, pp. 13–15). A redundant label used only to **check** nesting would have been good.
- **Expressions are the model of structure.** Their six principles are transparency of meaning and purpose, independence of parts, recursive application, narrow interfaces, and manifestness of structure (§6, pp. 15–16).
- **Extensible languages succeed only with:**
  - an efficient base;
  - **no syntactic extension**, only overloading of existing operators;
  - **no automatic coercions or defaults** other than those the programmer defines (§6, p. 17).
- **Procedures and parameters** (§10, pp. 22–23):
  - the effect on parameters must be "clearly manifest from its syntactic form";
  - the call site must distinguish in-, out- and in/out-parameters;
  - interfaces get the most rigorous compile-time check.
- **Types are design and documentation tools. Units belong in types.** "A language should enable the programmer to declare the units in which his numbers are expressed, so that a compiler can check that he is not confusing radians and degrees, adding heights to weights" (§11, p. 25).
- **Designing a feature is not designing a language** (§12, pp. 25–26). A feature designer works on one feature at a time and supplies:
  - a manual section with examples;
  - an implementation sketch;
  - a check for traps that cannot be caught at compile time;
  - comparison programs;
  - ideally "a simple proof rule".

  The language designer's task is "consolidation, not innovation". Final hint (p. 27): find out what users *really* want, then deliver it "at a small fraction of the cost".

### 2. Wirth, *On the Design of Programming Languages* (1974)
URL: https://web.eecs.umich.edu/~bchandra/courses/papers/Wirth_Design.pdf. Reprint pagination 23–30; OCR text.

- **Simplicity is not generality.** Euler's "simplicity through generality" gave a "high-level Turing machine" where flaws were undetectable. "The key … lies not so much in minimising the number of basic features … but rather in keeping the included facilities simple to understand in all their consequences of usage and free from unexpected interactions when they are combined" (p. 24).
- **Syntax must support the programmer, not just parse.** Rules must "prohibit the construction of ambiguities"; keywords must be concise and reserved; "Prolixity is to be avoided, as it introduces a wrong kind of redundancy" (p. 24).
- **Ask "how does your problem arise?", not "what do you want?"** Users will ask for jumps, typeless operands and addresses. Instead give them while/repeat with proof rules, case, typed pointers and records (pp. 25–26).
- **Restrictive rules beat generality.** Records instead of bit-packing "increases the 'volume' of a language; but significantly, it does not reduce its conceptual simplicity" (p. 26).
- **Transparency of cost.** "It is very important that the basic method of implementation of each feature can be explained independently from all other features … to give the programmer a good estimate of the computational effort involved" (p. 27).
- **Combinations are dangerous.** Two harmless features, such as packed records and dynamic arrays, can combine disastrously. The designer must foresee "all effects of their being used in combination" (p. 27).
- **Concluding rules** (p. 29):
  - Have a clear idea of how the language will be used.
  - Equate simplicity with "transparence, clarity of purpose, and integrity of concepts".
  - Use a grammar parseable by recursive descent with one-symbol lookahead.
  - Define the language in a mathematical formalism to find hidden inconsistencies, but not as a substitute for tutorial material.
  - Choose basic features "from the same level of abstraction".
  - Exclude incompatible features even if other languages have them.
  - Refrain from highly controversial features.
  - Make most checking compile-time.
  - "Keep the responsability for the design … confined to a single person."
- **Language design is engineering compromise** among contradictory demands (p. 28).

### 3. Steele, *Growing a Language* (1998)
URL: https://www.cs.virginia.edu/~evans/cs655/readings/steele.pdf. PDF page numbers are printed on the pages.

- **Design a language that can grow, rather than a small or a large one.** "I should not design a small language, and I should not design a large one. I need to design a language that can grow" (p. 5).
- **User definitions must look exactly like primitives.** APL failed because user words and built-in glyphs looked different. In Lisp, "new words defined by the user look like primitives and … all primitives look like words defined by the user" (p. 6). "The language should let work done by a user look just like what was designed at the start" (p. 7).
- **A design is a pattern for growth.** "A language design can no longer be a thing. It must be a pattern—a pattern for growth" (p. 12). Make some choices now and leave others for later (p. 9).
- **Prefer a few growth-enabling features to many features.** Steele's examples are generic types, user-defined operators and lightweight value types. "If we grow the language in these few ways, then we will not need to grow it in a hundred other ways" (pp. 10, 14).
- **Govern growth like a "shopping mall"**, between cathedral and bazaar, where curated libraries are backed by their sellers (p. 12). Start small, because a big language delivered at once fails (pp. 13–14).

### 4. Landin, *The Next 700 Programming Languages* (1966)
URL: https://www.cs.cmu.edu/~crary/819-f09/Landin66.pdf. CACM pp. 157–166.

- **Split a language into "a way of expressing things in terms of other things" and "a basic set of given things".** Problem orientation comes from the primitives, so many idiosyncrasies are "irrelevant to the alleged problem orientation" (p. 157). A language is "a family of languages" parameterized by primitives.
- **Separate decisions about structure from decisions about syntax** (p. 158). Use four layers: physical, logical, abstract syntax and a small applicative core. Everything else is "mere decoration" mapped into the kernel (pp. 158–159).
- **Expressive power should be by design, not accident; equivalences should hold without exception.** "There is great point in equivalences that hold without exception." Optimizing, checking and synthesis "depend on there being elegant equivalence rules" (p. 160).
- **Indentation (the "offside rule") can carry structure** if it is defined on vertical alignment rather than character widths (p. 160).
- **"Denotative" means "can be mapped into ISWIM without using jumping or assignment".** It is the property worth wanting (p. 162).
- **Add imperative features to a non-imperative base, not the reverse.** You then keep a non-imperative subset with full equational reasoning. Establish "safe areas … in which imperative features can be disregarded" (pp. 161, 164).
- **Problem orientation is "definitional extension" by axioms or definitions over the core** (p. 161).

### 5. Felleisen, *On the Expressive Power of Programming Languages* (1991)
URL: https://www.cs.tufts.edu/comp/150FP/archive/matthias-felleisen/expressive-as-published.pdf. Journal pagination 35–75; journal page = PDF page + 34.

- **A construct adds expressive power only if eliminating it needs a global reorganization**, rather than a local, compositional ("macro") translation (§1, p. 36; Def. 3.11, p. 50). Locally eliminable constructs are syntactic sugar and belong in the library or macro layer.
- **Test for real power: does adding the construct break existing operational equivalences?** Thm 3.14 (p. 51): constructs add power exactly when they can distinguish previously equivalent phrases.
- **The cost of power is weaker reasoning.** "An increase in expressive power is related to a decrease of the set of 'natural' (mathematically appealing) operational equivalences" (p. 73). Seek "expressive extensions … whose additional facilities do not invalidate operational laws".
- **Conciseness Conjecture.** Programs in more expressive languages "contain fewer programming patterns". Missing constructs (assignment, abort) cause "the occurrence of programming patterns throughout the entire program" (§5, pp. 68–70). Patterns are "an obstacle to an understanding of programs".
- **Polymorphic `let` adds real power over a monomorphic language** (p. 54). This is a formal justification for HM-style generalization.

### 6. McIver (& Conway) — design rules for intuitive languages (PPIG 2000 substitute for SE:E&P'96)
URL: https://ppig.org/files/2000-PPIG-12th-mciver.pdf. Proceedings pp. 181–192; PDF pages i–viii.

- **The 1996 rules** (p. ii/182, quoted as the McIver & Conway 1996 list):
  1. "Start where the novice is."
  2. "Use differing syntax to differentiate semantics."
  3. "Make the syntax readable and consistent."
  4. "Provide a small number of powerful, non-overlapping features."
  5. "Be especially careful with I/O … providing sensible default behaviours."
  6. "Provide better error diagnosis."
  7. "Choose the appropriate level of abstraction."
- **Rules added during GRAIL's design** (p. iii/183): "Avoid jargon"; "Favour simplicity over power"; "Avoid unexpected results"; "Never complicate the simplest programs"; and "Maximise 'knowledge in the world'".
  - Avoid unexpected results: "Implicit behaviours which silently change the state of a program … Where behaviour is more complex than the syntax expresses, the complexity should be made explicit, with extra syntax if necessary."
  - Maximise knowledge in the world: "each construct should be carefully crafted to contain as much information as possible in its keywords and general structure."
- **Minimize unproductive errors** (p. ii): trivial syntax errors are not a good learning opportunity.
- **Evidence:** the GRAIL group made 13.6 vs 31.1 syntax errors and 9.5 vs 17.8 logic errors compared with LOGO (both p < 0.01; pp. v–vi). Language choice measurably changes error rates.
- **GRAIL design choices:** `←` for assignment to avoid `=`/`:=` confusion; one arbitrary-precision numeric type; no pointers (p. iv).

### 7. Green & Petre, *Cognitive Dimensions* (1996)
URL: https://web.engr.oregonstate.edu/~burnett/CS589and584/CS589-papers/CogDimsPaper.pdf. Preprint, PDF pages.

- **A shared vocabulary for notation trade-offs** (PDF p. 11). Each of the 13 dimensions comes with a question:
  - **Abstraction gradient**: how high and low can abstraction go?
  - **Closeness of mapping**: what "programming games" must be learned?
  - **Consistency**: how much of the rest can be inferred?
  - **Diffuseness**: symbols per meaning.
  - **Error-proneness**.
  - **Hard mental operations**.
  - **Hidden dependencies**: "Is every dependency overtly indicated in both directions?"
  - **Premature commitment**.
  - **Progressive evaluation**.
  - **Role-expressiveness**: "Can the reader see how each component … relates to the whole?"
  - **Secondary notation**.
  - **Viscosity**: "How much effort is required to perform a single change?"
  - **Visibility**.
- **The dimensions trade off against each other** like physical state variables. Reducing viscosity affects other dimensions, so every design is a compromise (PDF pp. 11–12).
- **Hidden dependencies are a major error source** (§5.7, PDF pp. 26–27). Side effects are the textual form. Spreadsheets "tell which other cells it takes its value from, but … not … which other cells take their value from it". Computed targets defeat any remedy.
- **Premature commitment** arises when the notation forces decisions before information exists, for example ordering constraints (§5.8, PDF p. 28).
- **Role-expressiveness** is improved by meaningful identifiers, modularity and "beacons" (§5.10, PDF pp. 30–31).

### 8. Stefik & Siebert, *An Empirical Investigation into Programming Language Syntax* (2013)
URL: https://www.vidarholen.net/~vidar/An_Empirical_Investigation_into_Programming_Language_Syntax.pdf. Article 19, pp. 19:1–19:40.

- **Syntax measurably matters.** Novices using Perl and Java were not significantly more accurate than with **Randomo**, a language whose keywords were chosen at random. Quorum, Python and Ruby did better (abstract, p. 19:1; Table XXIII, p. 19:31).
- **Word choice is empirical.** Non-programmers rated `for`, `while` and `foreach` the three *least* intuitive loop words. `repeat` scored high (Table V, p. 19:12). Quorum's `repeat 10 times` was used correctly 58–85% of the time vs ~18% for Ruby's `for` (p. 19:33).
- **Notation decisions should be data-driven.** `=` for equality was used correctly by 67% of novices; `==` by 1 of 48 across four languages (p. 19:32). Adding English-like filler words (`then`, `end`, `in`) does *not* automatically help (pp. 19:32–33, Fig. 6).
- **Annotate types at declarations and infer inside bodies.** The paper cites evidence that static typing helps; novices omit annotations about half the time. Quorum 1.7 "removes most type annotations inside of methods, keeps annotations in method declarations, and keeps static type checking" (pp. 19:32–33).
- **Test design claims.** "Claims made by language designers should not simply be accepted, but subjected to rigorous experiment" with token-accuracy maps per construct (pp. 19:31, 19:36).

### 9. Plotkin & Pretnar, *Handling Algebraic Effects*
URL: https://homepages.inf.ed.ac.uk/gdp/publications/handling-algebraic-effects.pdf. LMCS; PDF page = printed page.

- **Effects are operations plus an equational theory.** The free model gives the monad. Exceptions, state, nondeterminism, I/O and time are all algebraic (abstract; p. 2).
- **A handler is a model of the theory, and handling is the unique homomorphism out of the free model** (p. 2). Handlers generalize exception handlers to any effect. Operations and handlers are dual: one constructs effects, the other deconstructs them.
- **One construct covers many policy mechanisms:** CCS relabelling and restriction, **timeout, rollback, stream redirection** and explicit nondeterminism (§3, pp. 13–17).
- **Timeout is a parameter-passing handler** (§3.4, p. 16). The handler threads `t_spent`. When `t + t_spent > t_wait` it stops and returns a default `x0`. This is a resource bound written as a handler, not as a keyword.
- **Rollback is a handler over state + exceptions** (§3.5, p. 16). A parameter-passing variant commits state only on success.
- **Handlers can be "incorrect"**, meaning they are not models of the theory, and correctness may be undecidable (p. 5; Def. 4.5, p. 25). The language must decide who is responsible for well-behaved handlers.

### 10. Leijen, *Koka: Programming with Row-polymorphic Effect Types* (2014)
URL: https://arxiv.org/pdf/1406.2061. EPTCS 153, pp. 100–126.

- **"The potential side-effects of a function are apparent in its type signature," and effects are inferred** (abstract, p. 100). `sqr : int → total int`. Adding `print` gives `io int` without rewriting the pure part (p. 100).
- **Effects are semantic, not labels.** An expression typed without `exn` never throws an unhandled exception. Without `div`, it terminates (p. 101; §6).
- **Choose effect polymorphism that keeps inference simple.** Row polymorphism with duplicate labels avoids union constraints (`µ1 ∪ µ2 ∼ µ3 ∪ µ4`) and subtyping, which "can make type inference undecidable" (p. 103). Duplicated labels give natural types to handlers/catch (§2.4, p. 104).
- **A small fixed base hierarchy** (p. 102–103): `total` ⊂ `pure = ⟨exn, div⟩` ⊂ `io`, plus `st⟨h⟩`.
- **Local state can be safely encapsulated** (runST-style) and combined with let-polymorphism without a value restriction (p. 101).
- **Restrict exception payloads to base values.** Otherwise the termination theorem fails (p. 112). Every feature must be checked against the theorems the type system promises.

### 11. Wadler, *Monads for functional programming* (1995)
URL: https://homepages.inf.ed.ac.uk/wadler/papers/marktoberdorf/baastad.pdf

- **Explicit data flow is both blessing and curse** (§2, PDF p. 2): "the ultimate in modularity" but also "the nadir of modularity. The essence of an algorithm can become buried under the plumbing."
- **Monads localize cross-cutting changes.** Adding error handling, **a count of operations performed** (a budget meter) or an execution trace becomes "redefine the monad and … a few local changes" (§2, PDF pp. 2–3).
- **The structure comes with laws** (§3, PDF p. 10), so effectful code keeps algebraic reasoning. Category theory found the structure, but no category theory is needed to *use* it (PDF p. 2).
- **Single-threaded state permits in-place update with pure semantics** (§4).

### 12. Hughes, *Why Functional Programming Matters* (1990)
URL: https://www.cs.kent.ac.uk/people/staff/dat/miranda/whyfp90.pdf

- **Modularity is limited by glue.** "The ways in which one can divide up the original problem depend directly on the ways in which one can glue solutions together … one must provide new kinds of glue" (§2, PDF p. 3). Scope rules and separate compilation "help only with clerical details".
- **There are two glues: higher-order functions** (§3) **and lazy evaluation** (§4).
- **Separate termination conditions from the computation.** "This allows termination conditions to be separated from loop bodies — a powerful modularization" (§4, PDF p. 9). The examples are numerical: Newton–Raphson `within eps`, differentiation and integration with Richardson elimination (§4.1–4.3).
- **Without the glue, programs become monolithic.** Alpha–beta "could be written only as a monolithic program" without laziness (§5–6, PDF p. 22).

### 13. Gabriel, *The Rise of "Worse is Better"*
URL: https://www.dreamsongs.com/RiseOfWorseIsBetter.html

- **There are two value orderings.** "The right thing" puts interface simplicity, correctness, consistency and completeness first. "New Jersey" puts implementation simplicity first.
- **The New Jersey approach spreads.** A simple, portable 50–80% solution spreads "like a virus", then improves toward 90%.
- **"The 50% solution has to be basically right"**, or the strategy fails.
- **Cautionary tale (PC-losering):** a simple implementation can push interface complexity (retry loops) onto every user.
- **Big designed-up-front systems take a long time to ship** ("the last 20% takes 80% of the effort").

### 14. Backus, *Can Programming Be Liberated from the von Neumann Style?* (1978)
URL: https://www.cs.cmu.edu/~crary/819-f09/Backus78.pdf. CACM pp. 613–641.

- **Diagnosis** (p. 613): conventional languages are "fat and weak". Causes are word-at-a-time style, semantics coupled to state transitions, an expression/statement split, no combining forms and no useful mathematical properties.
- **Assignment is the language-level von Neumann bottleneck** (§4, p. 616).
- **Keep the framework small and the changeable parts powerful** (§6, p. 617). "Suppose a language had a small framework which could accommodate a great variety of powerful features entirely as changeable parts." Von Neumann languages instead have "an immense framework and very limited changeable parts".
- **Combining forms come with an algebra of programs** (abstract, p. 613–614; §§11–12). Laws transform and prove programs "in the same language in which programs are written".
- **Couple semantics loosely to state** (§14). Applicative state transition systems allow one state transition per major computation.

### 15. Milner, *A Theory of Type Polymorphism in Programming* (1978)
URL: https://homepages.inf.ed.ac.uk/wadler/papers/papers-we-love/milner-type-polymorphism.pdf. JCSS pp. 348–375.

- **Two soundness theorems.** Semantic Soundness: "well-typed programs cannot 'go wrong'". Syntactic Soundness: if algorithm W succeeds, the program is well typed (abstract, p. 348).
- **Types can be inferred, without annotations, by unification** (§4). Annotations may still be demanded for intelligibility. Milner notes the tension: "to demand type specification for declared variables … leads to more intelligible problems, it is also convenient … to be able to leave out these specifications" (p. 349).
- **All type work happens at compile time**, so values need not carry types at run time (pp. 349–350).
- **Coercions and overloading are "somewhat orthogonal"** to the polymorphic discipline and are deliberately excluded (p. 349).
- **Imperative extensions (`letref`) make semantic soundness harder** (§5, p. 373). Introduce each feature with its proof obligations in hand.

### 16. Beurer-Kellner, Fischer, Vechev, *LMQL — Prompting Is Programming* (2023)
URL: https://arxiv.org/pdf/2212.06094

- **Language-model programming = scripted prompting + declarative constraints on output holes** (abstract; §3). A query has five parts: `decoder`, query body, `from` model, `where` constraints and `distribute` (Fig. 5, p. 7).
- **Constraints are high-level and eagerly enforced at decode time.** Token masks come from partial evaluation ("final" semantics and FollowMaps, §5, pp. 11–12), so the user never deals with tokenizer internals (§2, p. 6).
- **Front-end/back-end separation** (p. 2): programs are vendor- and model-agnostic.
- **Constraints are both semantics and optimization** (abstract; p. 3): they prune the search space, giving 26–85% cost savings and "up to 80% reduction of inference cost".
- **Bounds should be stated in user-level units** ("`len(words(JOKE)) < 20`", "`STOPS_AT`"), not model-specific tokens. Token limits "cannot be mapped 1-to-1 to longer sequences" (p. 6).

### 17. Khattab et al., *DSPy* (2023)
URL: https://arxiv.org/pdf/2310.03714

- **Replace hand-written prompt strings with declarative signatures.** A signature is a "natural-language typed declaration of a function", e.g. `question -> answer` (§3.1, p. 4). Hard-coded templates are "brittle and unscalable — conceptually akin to hand-tuning the weights" (p. 2).
- **Prompting techniques are parameterized modules.** `ChainOfThought` and `ReAct` are interchangeable implementations of a signature, defined in a few lines over `Predict` (§3.2, pp. 4–5).
- **The parameters are explicit:** which LM, instructions and field prefixes, and demonstrations (p. 5).
- **Compile programs against a metric.** "Teleprompters" optimize all modules to "maximize a given metric" (abstract; §4). The program, the data and the metric are the compiler's inputs (p. 2).
- **The same program can target small or large models** once compiled (abstract).

### 18. Armstrong, *Making reliable distributed systems in the presence of software errors* (2003)
URLs: https://erlang.org/download/armstrong_thesis_2003.pdf (printed page = PDF page − 12); https://www.erlang.org/doc/apps/stdlib/supervisor.html

- **Concurrency-oriented language properties** (§2.4.2, p. 22): strongly isolated processes; unique **unforgeable** process identifiers; no shared state; message passing only.
- **Error philosophy** (§4.3, p. 104): "Let some other process do the error recovery. If you can't do what you want to do, die. Let it crash. Do not program defensively." Error-handling code is generic and can be separated from worker code (§4.4, p. 107).
- **Supervision trees use AND/OR semantics** (§5.2.3, p. 122):
  - an AND supervisor restarts all children when one dies (dependent work);
  - an OR supervisor restarts only the dead child (independent work).
  - Goals are equated with invariants (p. 123).
- **An error is a deviation from the specification**, and the programmer must state which functions are expected never to raise (§5.3, pp. 123–124).
- **Restart intensity is a quota.** `{one_for_one, 5, 1000}` means "if the supervisor has to restart … more than 5 times in 1000 seconds then it itself will fail" (§6.5.2, p. 147).
- **Erlang/OTP later replaced that positional tuple with named keys:** `#{strategy => …, intensity => …, period => …}`. "The tuple format is kept for backward compatibility only. A map is preferred" (supervisor manual). This is a direct historical precedent for SEMA's budget problem: positional or unlabeled numeric quotas lost to named, typed fields.
- **Identify the error kernel**, the part that must be correct, and keep it small (App. B §4.2, p. 228).

### 19. Miller, *Robust Composition* (2006)
URL: http://www.erights.org/talks/thesis/markm-thesis.pdf. Printed page = PDF page − 18.

- **Least authority depends on how resources are designated** (§3.2, pp. 17–18).
  - `cp foo bar` passes *names*, so cp needs all the user's file authority.
  - `cat < foo > bar` passes *descriptors*, so cat needs only those two files.
  - Lexically scoped references are the "key-centric" style. Supporting POLA is more about *removing* name-centric (ambient) designation than adding features.
- **Capabilities bundle designation with permission**, which avoids Hardy's Confused Deputy (§3.5, p. 20).
- **"Only connectivity begets connectivity"** (§9.2.5, p. 68). Access comes from initial conditions, parenthood, endowment or introduction (`bob.foo(carol)`). Disjoint subgraphs cannot become connected.
- **Attenuation and revocation are ordinary code**, not kernel features (§9.3, pp. 68–70):
  - Redell's caretaker splits a reference into a forwarder plus a gate (`carol2Gate.disable()`). This gives temporal restriction of authority.
  - Membranes revoke a whole compartment.
  - Filtering forwarders restrict which messages pass.
- **Reason about authority (behaviour), not just permissions (topology)**, or best practice blinds the security analysis (§9.4, p. 70).
- **POLA applies fractally**, from organization to application, module and object (ch. 21).

### 20. Ragan-Kelley et al., *Halide* (PLDI 2013)
URL: https://people.csail.mit.edu/jrk/halide-pldi13.pdf

- **Decouple the algorithm** (pure functions over an infinite integer domain) **from the schedule** (when and where values are computed and stored, and how long they are kept) (§1, p. 2; §2–3, p. 3).
- **Schedule choices "can not change the meaning or results of the algorithm"** (§3, p. 3). They only change performance. This line is what makes autotuning safe.
- **A deliberately small, restricted core:** no higher-order functions, no dynamic recursion and no lists in the core. Constrained features are "added as syntactic sugar, but do not change the underlying representation" (§2, p. 3).
- **Order-dependent reductions are explicit** through reduction domains, which "bounds side effects" (§2, p. 3).
- **The approach pays off**: stochastic search over schedules gives up to 5× over hand-tuned C/CUDA, and invalid schedules are rejected (abstract; §5, p. 9).

### 21. Hu et al., *Taichi* (2019)
URL: https://yuanming.taichi.graphics/publication/2019-taichi/taichi-lang.pdf

- **Decouple data-structure layout from computation.** Kernels are written "as if they are accessing dense voxels while specifying the data arrangement independently" (Fig. 1 caption; abstract, p. 201:1).
- **A composable mini-language describes the data structure** (hierarchical sparse grids, §3.2). The compiler uses this declarative information for access optimization, vectorization and GPU code generation (§§3–4).
- **Retarget without code changes:** MPM, FEM and multigrid moved from CPU to GPU "without modifying the code", 8.2× faster (p. 201:12). Overall: "1/10th as many lines of code" and 4.55× faster than hand-optimized references (abstract).
- **Leaky abstractions in performance libraries couple computation to layout** (p. 201:2). A language-level separation is the fix.

### 22. Modelica Language Specification 3.5
URL: https://modelica.org/documents/MLS.pdf (printed page = PDF page − 1)

- **Acausal, equation-based modelling** "to facilitate reuse of modeling knowledge" (§1.1, p. 7). Models state physics and the compiler decides causality.
- **Units and quantities are first-class attributes.** `time` is implicitly `input Real time(final quantity="Time", final unit="s")` (p. 17). Records carry `unit="V"` (p. 46). A full unit-expression grammar conforms to SI (ch. 19, p. 277), e.g. `"N.m"`, `"kg.m/s2"`.
- **Balanced models enforce static well-formedness** (§4.7, pp. 46–47). The local number of unknowns must equal the local equation count, so "missing or too many equations can be detected and localized … before using the respective model". Modelica 3.0 removed a 2.2 construct whose combination with redeclaration produced unlocalizable errors. This is Wirth's "combination of harmless features" lesson, fixed by restriction.
- **The synchronous data-flow principle and single-assignment rule** (§8.4) give discrete events a clear semantics.

### 23. Orchard, Liepelt, Eades, *Graded Modal Types / Granule* (ICFP 2019)
URL: https://kar.kent.ac.uk/74450/1/paper.pdf. Article pages 110:1–110:30.

- **Some data is a resource with usage constraints**, and some programs have non-functional properties such as time that depend on data. Types should express this (§1, p. 110:1).
- **Grades are drawn from a resource algebra (a semiring)** that encodes how usage composes: sequencing adds, nesting multiplies (§2, pp. 110:2, 110:7). Examples: `t [0]` (drop), `t [2]` (copy twice), and **interval grades** `[0..1]`, `[1..1]` for lower and upper bounds (p. 110:5).
- **Graded monads index effects by a monoid; graded comonads index coeffects by a semiring.** One umbrella covers bounded reuse, sensitivity and scheduling constraints (p. 110:2).
- **The checker verifies grades statically** (SMT-backed in Granule).

### 24. Kennedy, units of measure (WMM'08) + F# reference
URLs: https://www.cis.upenn.edu/~bcpierce/wmm/wmm08/kennedy.pdf; https://learn.microsoft.com/en-us/dotnet/fsharp/language-reference/units-of-measure

- **Units are inferable types** with principal types and a practical algorithm (slide 1).
- **Unit correctness means invariance of behaviour under scaling.** A unit error does not "go wrong" operationally, so units must be checked statically (slides "Going wrong, intensionally/extensionally").
- **Unit polymorphism gives free theorems.** `foo : ∀u. num u → num u²` implies `foo(k·x) = k²·foo(x)` (slide "Polymorphism, extensionally").
- **F# syntax:** literals carry units (`1.0<cm>`, `55.0<miles/hour>`). Units form a normalized abelian group (`kg m s^-2` ≡ `m /s s * kg`). The checking is zero-cost at run time (F# reference).

---

## 2. The SEMA design canon (22 principles)

Each principle has: **Statement**, **Rationale**, **Sources**, and **Test** (a question a reviewer asks of any SEMA construct).

### C1. Simplicity is the master criterion; orthogonality and minimality are means
- **Statement:** A construct must be understandable "in all its consequences of usage" on its own and in combination. Feature count is secondary to how predictably features interact.
- **Rationale:** If the designer cannot predict the consequences, neither can users, compilers or LLM code generators.
- **Sources:** Hoare §2–3.1, pp. 4–7; Wirth pp. 24, 27, 29; Gabriel (simplicity first, but the core must be "basically right").
- **Test:** *Can the construct's meaning be stated in ≤ 1 paragraph without "except when…", and is every pairwise interaction with existing constructs (parallel, spawn, effects, contracts, budgets) specified?*

### C2. Small framework, powerful changeable parts; user definitions look like primitives
- **Statement:** Put as little as possible in the fixed grammar. Provide growth mechanisms (generics, operator overloading, value types, effects/handlers) so libraries extend the language seamlessly.
- **Rationale:** A large fixed framework makes a language "fat and weak". Seams between built-ins and user code block growth.
- **Sources:** Backus §6–7, p. 617; Steele pp. 5–7, 10–14; Landin p. 157 (a family parameterized by primitives); Hoare p. 17 (extend by overloading, not syntax).
- **Test:** *Could this construct be a prelude function, type or handler with the same ergonomics? If it needs a keyword, would a user-defined equivalent look different at the call site?*

### C3. Add a core construct only if eliminating it would need a global rewrite
- **Statement:** A feature belongs in the core only if it is not macro-expressible: its absence forces whole-program patterns, or it legitimately changes operational equivalences. Everything else is sugar with a documented desugaring.
- **Rationale:** Real expressiveness removes patterns, but it costs equational laws. Pay that cost only for real power.
- **Sources:** Felleisen Def. 3.11 p. 50, Thm 3.14 p. 51, Conciseness Conjecture pp. 69–70, p. 73; Landin p. 159 ("mere decoration" over the kernel); Halide §2 (sugar does not change the representation).
- **Test:** *Write the local desugaring of the construct into existing SEMA. If one exists, is the construct specified as that desugaring? If none exists, which equivalence does it break, and is that documented?*

### C4. Equivalences without exceptions
- **Statement:** Every language law (β, let-inlining, `parallel` ≡ `map` for pure bodies, handler laws) holds universally, or the boundary of the "safe area" where it holds is syntactically visible.
- **Rationale:** Optimizers, verifiers, refactoring tools and LLM rewrites depend on reliable laws.
- **Sources:** Landin p. 160; Backus (algebra of programs, pp. 613–614); Wadler §3 (monad laws); Plotkin & Pretnar (handlers as homomorphisms); Felleisen p. 73.
- **Test:** *State the rewrite laws this construct satisfies. Is there any context in which a law silently fails (e.g. a pure-looking call that is actually effectful, or a budget that changes the result)?*

### C5. Syntax mirrors semantics: different meanings get different syntax, the same meaning gets the same syntax
- **Statement:** One concept has one spelling everywhere. Distinct concepts must never share a spelling. Structure-repairing sugar is forbidden; redundancy is allowed only for *checking*.
- **Rationale:** Overlapping features and "syntactic rat poison" produce silent misreadings.
- **Sources:** McIver p. ii (differing syntax for differing semantics; small non-overlapping features); Hoare §5, p. 14 (labelled END); Wirth p. 24 (reserved keywords, no ambiguity); Green & Petre (consistency).
- **Test:** *Is the same quantity, effect or concept written identically in every place it can appear (clause, `with`, record, policy, CLI flag)? Does the same keyword mean different things in different constructs?*

### C6. Readability over writability; maximize "knowledge in the world"
- **Statement:** A construct should carry its meaning in its keywords and structure. A reader without the manual should be able to tell what each field denotes, its unit, its scope and what happens at the boundary.
- **Rationale:** Programs are read far more than written, by humans, LLMs and auditors. Implicit conventions consume working memory.
- **Sources:** Hoare p. 3, §3.5 pp. 11–12; McIver p. iii (knowledge in the world, avoid jargon); Green & Petre (role-expressiveness, hidden dependencies).
- **Test:** *Show the construct to someone who knows only the surface syntax. Can they say, from the text alone, what each argument means, its unit, whether it is per-call or cumulative, and what happens on violation?*

### C7. Choose tokens with evidence, not tradition
- **Statement:** Keyword and operator choices for new surface syntax should be validated, at least informally, against intuitiveness data. Avoid C-isms and English filler that do not test well.
- **Rationale:** Some traditional C-style syntax is measurably no better for novices than random keywords.
- **Sources:** Stefik & Siebert pp. 19:12, 19:31–33, 19:36; McIver pp. v–vi.
- **Test:** *Is there any evidence (survey, token-accuracy map, LLM error rate on generated code) that this keyword is understood as intended? Would a non-expert guess its meaning?*

### C8. A small, context-free, LL(1)-friendly grammar with excellent diagnostics
- **Statement:** Keep the grammar parseable by recursive descent with bounded lookahead. Error recovery and pinpointed diagnostics are first-class design goals.
- **Rationale:** What is simple for the parser is simple for the human. The real work is handling ill-formed programs.
- **Sources:** Wirth pp. 28–29; Hoare §5, pp. 13–15; McIver (better error diagnosis).
- **Test:** *Can the construct be recognized with one or two tokens of lookahead? When it is malformed, does the error message name the construct and the expected token?*

### C9. Security: every error is caught statically or cheaply at run time, never by implementation accident
- **Statement:** Every violation (type, unit, effect, budget, capability) is a compile error or a typed, explicable runtime error. The checks are identical in development and production.
- **Rationale:** Behaviour that is "inexplicable in terms of the language itself" destroys trust.
- **Sources:** Hoare p. 4 and §3.2 p. 7; Milner p. 348 ("cannot go wrong"); Wirth p. 29; Koka §6.
- **Test:** *What is the exact observable behaviour when this construct's condition is violated? Is it typed, journaled and the same under `SEMA_STRICT` and in release? Can any violation be silently ignored?*

### C10. Effects are visible in types; a pure core with effects grafted on
- **Statement:** A function's signature states its effects, with polymorphic rows and inference. The pure or total subset keeps full equational reasoning.
- **Rationale:** You cannot reason about or govern what you cannot see. Bolting purity onto an imperative base fails.
- **Sources:** Leijen pp. 100–104; Landin pp. 161, 164; Backus p. 613; Wadler §2.
- **Test:** *Does every capability this construct can exercise (model call, spawn, I/O, clock, randomness, budget consumption) appear in the effect row? Is the row inferred, with annotation needed only at public boundaries?*

### C11. Effects are operations; policies are handlers
- **Statement:** Retry, timeout, rollback, mocking, redirection, metering and budgets should be expressed as handlers over effect operations, with a documented correctness obligation (the handler is a model of the effect theory). Avoid one bespoke keyword per policy.
- **Rationale:** One construct covers what otherwise becomes N special forms with N interaction rules.
- **Sources:** Plotkin & Pretnar pp. 1–2, §3.4–3.6 (timeout, rollback, redirection), Def. 4.5; Wadler §2 (operation counting as a monad).
- **Test:** *Is this policy construct expressible as a handler? If it is a keyword instead, what does the keyword buy that the handler cannot, and is the keyword specified by desugaring to the handler?*

### C12. Glue first: compose generators with selectors, and separate termination from computation
- **Statement:** Provide composition operators (higher-order functions, streams, lazy or bounded iteration) so that what to compute and when to stop are separate modules.
- **Rationale:** Modularity is bounded by the available glue. Stopping rules (convergence, budget, deadline) must not be welded into loop bodies.
- **Sources:** Hughes §2 p. 3, §4 p. 9, §6 p. 22; Backus (combining forms).
- **Test:** *Can the stopping condition of this construct (convergence tolerance, budget, deadline, quorum) be changed without touching the body that generates candidates?*

### C13. Annotate interfaces, infer bodies; inference must be principal and decidable
- **Statement:** Annotations are required at declaration boundaries (functions, agents, circuits, module exports) and inferred everywhere else. Every extension (effects, units, grades) must preserve principal, decidable inference.
- **Rationale:** This gives safety plus low ceremony. Boundary annotations are documentation.
- **Sources:** Milner pp. 348–350, §4; Stefik & Siebert pp. 19:32–33; Koka p. 103 (avoid subtyping on rows); Felleisen p. 54 (polymorphic let).
- **Test:** *Does this construct require annotation inside bodies? Does it introduce constraints (unions, subtyping) that threaten principal types?*

### C14. Units and dimensions live in types
- **Statement:** Physical quantities and resource quantities (tokens, calls, seconds, bytes, joules) carry statically checked units. Literals carry units syntactically (`2s`, `512MB`, `3.0<m/s>`), not as strings.
- **Rationale:** Units make dimensional errors type errors, cost nothing at run time, and give free theorems (scaling invariance). This is essential for both the physics flagship and the budget vocabulary.
- **Sources:** Hoare §11, p. 25; Kennedy WMM'08; F# reference; Modelica ch. 19 and p. 17.
- **Test:** *Could two arguments of this construct be swapped, or a value in the wrong unit be passed, without a compile error? Is any quantity encoded as a string or bare integer whose unit lives only in documentation?*

### C15. Explicit where it changes meaning, defaults where it does not
- **Statement:** No implicit coercions or silent defaults that change program meaning. Defaults are fine for choices that cannot change results (formatting, scheduling). Anything that can change results or failure modes must be visible at the site or in the signature.
- **Rationale:** Implicit behaviour that "silently change[s] the state of a program" violates expectations. Coercions make results "nearly right".
- **Sources:** Hoare pp. 11–12, 17, 25; Wirth p. 26 (pointer rule 3: no automatic coercion); McIver p. iii (avoid unexpected results); Halide §3 (schedule may be implicit because it cannot change meaning).
- **Test:** *If this default were different, could the program's output or failure behaviour change? If yes, is the default visible at the use site, in the signature, or in a single named profile?*

### C16. Disjointness and locality: scope equals lifetime equals authority
- **Statement:** A name's static scope bounds its lifetime and the reach of its effects. Two names never alias mutable state unless the syntax makes it explicit. Updates name their target.
- **Rationale:** Disjoint variables let the reader consider only the named target. Aliasing reintroduces the "entire machine" as the interface.
- **Sources:** Hoare §8–10, pp. 19–24; Wirth p. 25; Koka (runST encapsulation, p. 101); Armstrong §2.4.2 (no shared state).
- **Test:** *Can this construct cause an effect on state or resources not named in its arguments, its effect row, or an enclosing `with` scope?*

### C17. Capabilities over ambient authority; attenuate by wrapping
- **Statement:**
  - Authority (tools, models, network, files, budget, spawn rights) is held as an unforgeable reference and passed explicitly, never looked up by name from an ambient namespace.
  - Children get only what their parent passes.
  - Attenuation, revocation and quotas are ordinary wrappers (caretaker, membrane, forwarder).
- **Rationale:** "Only connectivity begets connectivity." Bounds on authority become graph-reachability arguments. Name-centric designation causes confused deputies.
- **Sources:** Miller §3.2 pp. 17–18, §3.5, §9.2.5–9.4 pp. 67–70, ch. 21; Armstrong §2.4.2 (unforgeable Pids).
- **Test:** *Where does this construct get its authority? Could a spawned agent, tool or model obtain a capability or budget its parent did not explicitly hand it? Is revocation expressible?*

### C18. Isolate, supervise, let it crash; keep the error kernel small
- **Statement:** Agents, tasks and workers are isolated units supervised by explicit trees. The trees use named restart strategies (one-for-one, i.e. OR; one-for-all, i.e. AND) and named restart-intensity quotas. Workers do not program defensively. Recovery code is generic and lives in supervisors. The trusted error kernel is identified and small.
- **Rationale:** Fault tolerance comes from structure, not from try/except sprinkled through workers. Self-evolving or LLM-generated code especially needs a crash boundary.
- **Sources:** Armstrong §4.3–4.4 pp. 104–107, §5.2.3 p. 122, §6.5 p. 147, App. B p. 228; OTP supervisor manual (map flags).
- **Test:** *When this agent or task fails, who restarts it, with what strategy, and how many times per period before escalation? Is all of that visible in one declaration, with named fields?*

### C19. Separate algorithm from schedule and data layout; the schedule cannot change meaning
- **Statement:** "What" (pure kernels, equations, agent logic) and "how/where" (placement, parallelism, tiling, data layout, model or worker selection) live in separate declarations. The language guarantees that the latter cannot change results, only cost and success.
- **Rationale:** This enables autotuning, CPU/GPU retargeting and LLM-driven optimization without semantic risk, with large performance gains for little code.
- **Sources:** Halide §1–3 pp. 2–3, §5; Taichi abstract and pp. 201:1–2, 201:12; DSPy (program vs. compiled parameters).
- **Test:** *Can changing this annotation or profile change the program's output? If yes, it is semantics and belongs in the algorithm or signature. If no, is the compiler or runtime free to choose it?*

### C20. Static well-formedness for models: balance, conservation and dimensions
- **Statement:** Declarative physical or multiscale models get structural checks before execution (equation and unknown balance, unit consistency, conservation, causality), localized to the offending component.
- **Rationale:** Errors in large composed models are otherwise found late and are unlocalizable. Modelica had to restrict a feature to make the errors localizable.
- **Sources:** Modelica §4.7 pp. 46–47, ch. 19; Hoare (compile-time checks); Wirth p. 27 (combinations).
- **Test:** *For a composed simulation, can the checker report "component X has N equations for M unknowns" or "flux at interface Y has inconsistent units" before running?*

### C21. Model calls are typed, constrained programs; prompts are compiled parameters
- **Statement:**
  - A model call has a typed signature (inputs, outputs and their meaning).
  - Declarative output constraints are enforced during decoding where possible, in user-level units.
  - Hand-written prompt text is a *parameter* that a compiler or optimizer may tune against a declared metric, not the program.
  - Probabilistic results cross into symbolic code only through a typed checking boundary.
- **Rationale:** This is the neurosymbolic core. Constraints are both semantics and cost optimization. Hand-tuned strings are "brittle … akin to hand-tuning the weights".
- **Sources:** LMQL abstract, §3, §5, p. 6; DSPy §3.1–3.2, §4, p. 2; Plotkin & Pretnar (model.invoke as an operation that handlers can mock, replay or meter).
- **Test:** *Does this agent or model construct declare a typed signature, machine-checkable constraints, and a metric? Could an optimizer change its prompt or model while the type and contract guarantee that callers remain correct?*

### C22. Feature discipline: one feature at a time, manual section, examples, proof rule; one design authority
- **Statement:** Each new construct ships with:
  - a manual section with examples;
  - an implementation sketch with a cost model;
  - a list of traps not caught statically;
  - comparison programs against alternatives;
  - ideally a proof or typing rule.

  Language-level integration is consolidation by a single design authority. Avoid controversial or untried ideas in the core, and evaluate every feature with the cognitive-dimensions vocabulary (viscosity, hidden dependencies, premature commitment, role-expressiveness).
- **Rationale:** This avoids half-realized features, which is the owner's complaint, and keeps the language coherent as it grows.
- **Sources:** Hoare §12, pp. 25–26, conclusion p. 27; Wirth p. 29; Green & Petre pp. 11–12; Steele p. 12 ("shopping mall" curation); Gabriel ("basically right" 50%).
- **Test:** *Does the construct have its manual section, at least two contrasting examples, a typing or semantic rule, a stated cost model, and a list of non-statically-caught traps? Has it been assessed for viscosity and hidden dependencies?*

---

## 3. Using the canon as a review checklist

For any SEMA construct (`circuit`, `agent`, `simulate def`, `parallel`, `spawn`, `heal`, `monitor`, `policy`, `worker`), run the 22 tests above. The highest-yield subset for agent and circuit declarations:

- **C5** (one spelling)
- **C6** (knowledge in the world)
- **C9** (violation semantics)
- **C10** (effects in types)
- **C11** (policy as handler)
- **C14** (units)
- **C15** (explicit where it changes meaning)
- **C17** (capabilities)
- **C18** (supervision)
- **C19** (algorithm vs schedule)

---

## 4. Applying the canon to agent/circuit budgets

### 4.1 What SEMA has today

I read these files only to ground the analysis. No edits.

- **Circuit clause** — `docs/SYNTAX.md:1103`:
  `circuit synthesize(goal: Goal) -> Report !{model.invoke, agent.spawn}:` followed by `budget agents=12, spawn_depth=2, model_calls=48, tokens=120_000`. The same shape appears at `docs/LANGUAGE.md:5179` and `examples/agent-research/src/main.sema:20`.
- **Agent clause** — `docs/SYNTAX.md:1099` (`budget model_calls=8, tokens=12_000`); `docs/LANGUAGE.md:5175`.
- **Lexically scoped form with different key names** — `docs/LANGUAGE.md:683-694`: `with budget(tokens=N, calls=M) as b:` and `with budget(calls=200, tokens=1_000_000) as b:`. The clause says `model_calls`; this form says `calls`. "Meters and budgets nest; each call attributes to all enclosing frames" (`:685-686`).
- **"Canonical" dimension list** — `docs/LANGUAGE.md:1324-1328`: `tokens`, `time`, `deadline`, `model_calls`, `vram`, `kv`.
  - It omits `agents` and `spawn_depth` (used in circuits) and `calls` (used by `with budget`).
  - Durations are *quoted strings* (`"2s"`, `"50ms"`).
  - The same word `budget=` is reused by `heal` to mean "attempts per window" (`:1327`).
- **A third spelling of the same quantity in a record** — `examples/agent-scientific/src/main.sema:47-50`: `budget agents=8, spawn_depth=2, model_calls=16, tokens=12000` next to `AgentEnvelope(..., max_model_calls=2, ...)`.
- **Placeholder budgets in deterministic projection circuits** — `examples/dentate-os-simulator/src/main.sema:473` and `examples/os-simulator-world-model/src/main.sema:200`: `budget agents=1, spawn_depth=0, model_calls=1, tokens=1`. In Green & Petre's terms this is a "programming game" and premature commitment: a mandatory clause filled with dummy values.
- **Mixed value kinds in one clause** — `docs/SYNTAX.md:75`, `docs/RUNTIME.md:371`: `budget tokens=32, time="1s"` and `budget vram="512MB", kv=65536, model_calls=3` mix integers, quoted durations and quoted byte sizes.
- **Units are acknowledged future work** — `docs/LANGUAGE.md:6085` lists "units/dimensional analysis on scalar types" as open.

**Questions a reader cannot answer from the syntax alone** (C6 fails). Each is a hidden dependency in Green & Petre §5.7 terms:
1. **Accounting scope.** Is `tokens=120_000` the circuit's own calls only, or does it include every spawned or called agent's spend? Each agent also declares its own `tokens`. Are those slices of the parent's budget or additional to it? `docs/LANGUAGE.md:685` answers this for `with budget` (attribute to all enclosing frames) but not explicitly for the clause.
2. **Which tokens:** prompt, completion or total? The `meter` exposes all three (`:680-681`); the budget key does not say which.
3. **What `agents=12` counts:** concurrently live agents, or the total spawned over the circuit's lifetime? Does a `parallel [...]` call of an `agent` count as an agent?
4. **Where `spawn_depth=2` starts counting:** is the circuit at depth 0 or 1? Does a called (not spawned) agent increase depth?
5. **Per-invocation or per-loop:** for agents, does `model_calls` bound one call or the whole model↔tool loop? (`:5189-5191` suggests the loop.)
6. **Hard cap, soft target or estimate**, and **what happens at exhaustion:** typed `BudgetExceeded`, partial result, cancellation of children? This is in prose (`:5191`, `:2491`), not at the site.
7. **Units:** tokens of which tokenizer? `time` as wall clock or CPU? Is `time` different from `deadline`?

### 4.2 What the literature recommends, construct by construct

**(a) A budget is a typed record value, not an ad-hoc keyword list.** (C5, C6, C2)
- Precedents:
  - Wirth replaced untyped packed words with records whose components "ha[ve] a distinct name and a distinct type. Its proper usage can be completely checked by compiler and program reader alike" (p. 26).
  - Erlang/OTP moved the supervisor quota from the positional `{one_for_one, 5, 1000}` (Armstrong p. 147) to a named map and now says "the tuple format is kept for backward compatibility only. A map is preferred" (OTP manual).
  - Steele: user-defined values should look like built-ins.
- **Recommendation:** define one prelude type, e.g. `Budget`, with documented, typed fields. Use that *same* type in every place a budget appears:
  - agent and circuit clauses,
  - `with budget(...)`,
  - `AgentEnvelope`,
  - policy `budget` rules,
  - `worker` profiles,
  - CLI and journal output.

  The clause `budget …` then becomes sugar for passing a `Budget` value (C3: document the desugaring). This removes the `calls` / `model_calls` / `max_model_calls` triplication and gives hover docs, completion and type errors for free.
- **Test (C5):** *exactly one spelling per dimension, everywhere.*

**(b) Units in the types and literals.** (C14)
- Precedents:
  - Hoare p. 25 asks for declared units the compiler checks.
  - F#: `1.0<cm>`, normalized unit algebra.
  - Modelica: `unit="s"`, SI grammar.
  - Kennedy: units are zero-cost and inferable.
- **Recommendation:**
  - Give each dimension a distinct resource unit: `tok`, `call`, `agent`, plus SI time and bytes.
  - Write durations and sizes as literals (`2s`, `250ms`, `512MB`), not strings.
  - Separate counts of different things so that `model_calls=120_000, tokens=48` is a type error rather than a silent swap.
  - Unify this with the planned dimensional analysis for physics (`docs/LANGUAGE.md:6085`). One unit system can serve both the multiscale simulation and resource accounting.
  - Make the time dimension say which clock it means: `wall` vs `cpu`.
  - Collapse `time` and `deadline` into one concept with two variants: relative duration vs absolute instant.

**(c) Name the accounting law and the scope in the syntax.** (C6, C16, C12)
- Precedents:
  - Granule grades come from a declared resource algebra (semiring/monoid) that defines how usage composes in sequence and in parallel (pp. 110:2, 110:7).
  - Hughes separates termination from generation (§4).
  - Wadler's operation-count monad makes counting a property of the composition, not of each call (§2).
- **Three kinds of quantity are mixed in one clause today.** They compose differently, so they deserve different syntactic categories (McIver: "differing syntax to differentiate semantics"):
  1. **Consumable resources**: `tokens`, `model_calls`, `cost`, `cpu_time`. These add across sequential and parallel composition and nest by inclusion (a child's spend counts against every ancestor, as `with budget` already specifies, `docs/LANGUAGE.md:685`).
  2. **Time bounds**: `wall` duration or deadline. These add sequentially but take the *max* across parallel branches.
  3. **Structural bounds of the agent tree**: `max_live_agents` (concurrency), `max_spawned_total`, `max_depth`. These are not consumable; they are properties of the supervision tree (see (e)).
- **Recommendation:** make "total, including descendants" vs. "per call" explicit in field names or record nesting. For example `Budget(total = Spend(tokens = 120_000 tok, model_calls = 48 call), per_call = Spend(tokens = 4_000 tok))`, or two clauses `budget total {...}` / `budget each {...}`.
- State the default at the declaration form, not in prose. Per C15 it changes meaning, because it decides when `BudgetExceeded` fires.

**(d) Scoping via `with` is a handler; make the clause its sugar.** (C11, C10, C9)
- Plotkin & Pretnar's timeout handler (§3.4, p. 16) is a budget: a parameter-passing handler that intercepts `delay` operations, threads `t_spent`, and returns a default `x0` when the bound is crossed.
- A token or call budget is the same construction over SEMA's `model.invoke`/`agent.spawn` operations:
  - the handler's parameter is the remaining `Budget`;
  - each intercepted operation decrements it;
  - exhaustion either raises `BudgetExceeded` or resumes with a declared fallback.
- **Recommendation:**
  - Specify `with budget(B):` as installing such a handler.
  - Specify the agent/circuit `budget` clause as "the body runs under `with budget(B)`" (C3 desugaring).
  - Allow an explicit exhaustion clause at the site, e.g. `else => fallback` or `on BudgetExceeded => ...`, so the violation behaviour is visible where the bound is declared (C9; Green & Petre hidden dependencies).
- This also makes mocking, replay and metering the same mechanism (Koka/Plotkin–Pretnar: one construct, many policies). The effect row `!{model.invoke, agent.spawn}` already states which operations the handler intercepts. That keeps effects (C10) and budgets aligned: a function with no `model.invoke` in its row provably consumes no model budget, so it should not be forced to declare one. That would remove the `tokens=1` placeholders.

**(e) Agent-tree bounds are supervision-tree parameters; use an Erlang-style supervisor spec.** (C18)
- `agents=12, spawn_depth=2` are not "budgets" in the consumable sense. They describe the *shape and failure policy* of a supervision tree.
- Armstrong separates:
  - **strategy**: AND (`one_for_all`) vs OR (`one_for_one`), p. 122;
  - **restart intensity**: `intensity` restarts per `period`, p. 147 / OTP manual;
  - **child spec**: restart type, shutdown timeout.
- **Recommendation:** a named `supervise` or `Supervision` record on circuits with fields such as:
  - `strategy = one_for_one | one_for_all`
  - `max_live = 12 agent`
  - `max_depth = 2` (root = 0, stated in the type's doc)
  - `restarts = 3 per 60s`
  - `on_escalate = fail | degrade(fallback)`

  The circuit then reads as two orthogonal clauses: `budget` (consumables) and `supervise` (tree shape and recovery). SEMA's existing `heal budget=/window=` (`docs/LANGUAGE.md:1327`) is restart intensity under another name. Fold it into the same `restarts = N per T` field to restore one spelling (C5) and free the word "budget" for consumables only.

**(f) Budgets are capabilities that are passed and attenuated, never ambient.** (C17)
- Miller: authority flows only by introduction, and attenuation is a wrapper (caretaker, forwarder) (§9.2–9.3). "Only connectivity begets connectivity" (p. 68).
- Applied to budgets:
  - A parent holds a `Meter`/`Budget` capability.
  - `spawn` and agent calls receive an explicit *slice* (`spawn writer(evidence) with budget b.slice(tokens = 20_000 tok)`).
  - The child cannot spend more than it was handed, and the parent can revoke an unspent slice (caretaker).
  - Default slicing (e.g. "share the parent's remainder") must be a named policy, not implicit (C15).
- This answers question (1) in §4.1 *syntactically*: inclusion is the only possibility, because a child's budget is a sub-capability of the parent's. It also gives governance of self-evolving code a clean invariant: generated code cannot mint budget, tools or models it was not passed. This is the reachability bound.

**(g) Static checking of budget consistency.** (C9, C20, C13)
- Modelica rejects unbalanced models before simulation (§4.7). Granule checks grade arithmetic statically. LMQL uses constraints to prune ahead of time.
- **Recommendation:** when callee budgets are statically known, the checker should flag circuits whose declared total is less than the guaranteed minimum. Example: a circuit that fans out `parallel` over N statically known questions to an agent with `model_calls=2`, plus a writer with `model_calls=1`, under a circuit cap of `model_calls < 2N + 1`.
  - Report it like Modelica's balance errors: "`researcher × 8` needs ≥ 16 call; `writer` ≥ 1 call; declared 16 call".
  - Interval grades (`[lo..hi]`, Granule p. 110:5) express both the guaranteed minimum and the cap.
- **Annotation policy** (C13; Stefik pp. 19:32–33):
  - require budgets on *public* agents and circuits that perform `model.invoke`/`agent.spawn`, as SEMA already does at `assure silver` for `model_calls` (`docs/LANGUAGE.md:5191-5192`);
  - infer budgets for internal helpers;
  - never require them on functions whose effect row cannot consume them.

**(h) Bounds in user-level units, enforced eagerly where possible.** (C21)
- LMQL argues bounds should be in task units (words, sentences, stop phrases) and enforced during decoding, because token caps "cannot be mapped 1-to-1" (p. 6). They are also a cost optimization (26–85%).
- **Recommendation:** keep model-specific token caps as *resource* budgets, but let `ensure`/`where`-style output constraints carry semantic length bounds (`len(words(result.summary)) <= 80`). Have the runtime use those constraints for early stopping and masking.

**(i) Keep the schedule out of the semantics.** (C19)
- Halide: the schedule cannot change meaning.
- Hard caps *do* change meaning, because they decide whether `BudgetExceeded` is raised, so they belong in the signature or contract.
- `vram`, `kv`, lane and placement hints do not change results. Per C19 they belong in `worker`/scheduling profiles (which SEMA already has, `docs/RUNTIME.md:366-373`), not mixed into the same `budget` clause as tokens.
- **Test for each field:** *can changing it alter the output, or only cost and latency?* The first kind goes in `budget`; the second goes in the schedule or profile.

### 4.3 One possible spelling, for illustration only

This only shows how the principles combine. The design decision belongs to Main and the owner.

```sema
circuit synthesize(goal: Goal) -> Report !{model.invoke, agent.spawn}
    budget total(tokens = 120_000 tok, model_calls = 48 call, wall = 90s)   # consumable; includes all descendants
    supervise(strategy = one_for_one, max_live = 12 agent, max_depth = 2,   # tree shape; root depth = 0
              restarts = 3 per 60s, on_escalate = fail)
    else BudgetExceeded as e => Report.partial(e.spent)                      # violation behaviour at the site
:
    evidence = parallel [researcher(q) with budget.slice(tokens = 8_000 tok) for q in goal.questions]
    return (spawn writer(evidence) with budget.remaining()).join()?
```

How this answers the principles:
- `Budget`, `Supervision` and `Spend` are ordinary prelude record types (C2, C5); the clauses are sugar for handler installation (C3, C11).
- Units are typed literals (C14).
- "Total including descendants" is in the syntax (C6).
- Tree shape is separated from consumables (McIver, Armstrong).
- Exhaustion behaviour is visible (C9).
- Children receive explicit slices (C17).
- The checker can verify `8_000 tok × |questions| + writer ≤ 120_000 tok` whenever `|questions|` is known (C20).

### 4.4 Budget review checklist

1. Is each dimension spelled identically in clause, `with`, record, policy, profile, CLI and journal? (C5)
2. Is every value unit-typed, with no quoted durations or sizes and no unitless counts? (C14)
3. Does the syntax state per-call vs. total, and whether descendants are included? (C6, C16)
4. Is exhaustion behaviour declared at the site and typed? (C9)
5. Are consumables, time bounds, tree-shape bounds and schedule hints in different syntactic categories? (C5, C18, C19)
6. Is the clause specified as sugar for a handler over the effect row's operations, and are functions without those effects exempt? (C3, C10, C11)
7. Do children get budget only by explicit slice, with revocation possible? (C17)
8. Can the checker prove budget sufficiency, or flag insufficiency, for statically known fan-out? (C20, C13)
