# Crisis Logistics

This example models a regional disaster-response coordination system. It ingests
reports from agencies and public channels, deduplicates and geocodes incidents,
allocates scarce resources, and produces public briefings without letting
untrusted reports gain execution or network authority.

The project is deliberately split like a real service:

- `src/domain.sema` defines semantic data types and invariants.
- `src/models.sema` pins generator, verifier, embedder, and reranker models.
- `src/policies.sema` contains policy envelopes for agencies, responders, and
  public communications.
- `src/ingest.sema` handles noisy reports and semantic deduplication.
- `src/dispatch.sema` plans resource movement with deterministic constraints and
  model-assisted summaries.
- `src/supervision.sema` defines restart/degrade/heal behavior.
- `src/main.sema` wires the service.

The code is not intended to compile today. It is a language-design specimen for
reviewing Sema syntax at scale.
