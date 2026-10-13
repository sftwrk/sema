---
title: "semantic-library"
description: "Consumer fixture. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 47
---

> Consumer fixture. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **gold**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

Read the maintained [project README and prerequisites](https://github.com/Xpitfire/sema/blob/main/examples/semantic-library/README.md) before running.

## Profiles and prerequisites

- **consumer-fixture**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{"SEMA_LIBRARY_PROFILE":"consumer-fixture","SEMA_DETERMINISTIC":"1"}`.

## Source preview

Named real-context fragment: [`examples/semantic-library/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/semantic-library/src/main.sema), lines 1–80 of 108. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
from semantic_library.domain import Audience, Book, Chapter, Citation, Claim, ClaimStatus, Paper
from semantic_library.operators import integrate, redact
from semantic_library.policies import LibrarySynthesis

assure gold

pub struct LibraryPass:
    sem "Inspectable consumer draft results, not publication approval"
    profile: str
    integrated: Book
    redacted: Book

def text_field(value: str) -> str !{}:
    require len(value) > 0
    return value

def year_field(value: int) -> int !{}:
    require 1400 <= value <= 2200
    return value

def authors_field(value: list[str]) -> list[str] !{}:
    require len(value) >= 1
    for author in value:
        ensure len(author) > 0
    return value

def parse_audience(value: str) -> Audience !{}:
    match value:
        case "general":
            return Audience.general
        case "technical":
            return Audience.technical
        case "legal":
            return Audience.legal
        case "scientific":
            return Audience.scientific
        case _:
            ensure false
            return Audience.general

def parse_status(value: str) -> ClaimStatus !{}:
    match value:
        case "asserted":
            return ClaimStatus.asserted
        case "supported":
            return ClaimStatus.supported
        case "contradicted":
            return ClaimStatus.contradicted
        case "removed":
            return ClaimStatus.removed
        case _:
            ensure false
            return ClaimStatus.removed

def parse_citation(raw: dict[str, any]) -> Citation !{}:
    # Preserve bibliographic integer provenance before typed integer admission.
    require domain_of(raw["year"]) == "machine_int"
    return Citation(title=text_field(raw["title"]), authors=authors_field(raw["authors"]), year=year_field(raw["year"]), uri=text_field(raw["uri"]))

def parse_claim(raw: dict[str, any]) -> Claim !{}:
    return Claim(id=text_field(raw["id"]), text=text_field(raw["text"]), citation=parse_citation(raw["citation"]), status=parse_status(raw["status"]))

def parse_claims(raw: list[dict[str, any]]) -> list[Claim] !{}:
    mut claims: list[Claim] = []
    for item in raw:
        claims.append(parse_claim(item))
    return claims

def parse_citations(raw: list[dict[str, any]]) -> list[Citation] !{}:
    mut citations: list[Citation] = []
    for item in raw:
        citations.append(parse_citation(item))
    return citations

def parse_chapter(raw: dict[str, any]) -> Chapter !{}:
    return Chapter(title=text_field(raw["title"]), body=text_field(raw["body"]), claims=parse_claims(raw["claims"]))

def parse_chapters(raw: list[dict[str, any]]) -> list[Chapter] !{}:
    mut chapters: list[Chapter] = []
    for item in raw:
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/semantic-library) contains 7 admitted source files and 14 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `assurance`
- `domain`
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
- `operators`
- `policies`
- `templates`
