# LangGraph-shaped orchestrator-worker fixture

This bounded deterministic fixture exercises Sema fan-out, ordered merge,
metering, circuit memoization, and selective invalidation. Its Python reference
is a small standalone behavioral model; it does not import or execute
LangGraph, so it is not an upstream-parity oracle.

The production parity lane must pin and execute LangGraph itself and compare
canonical state plus events for dynamic workers, one retryable failure,
checkpoint recovery, approval interrupt/resume, replay/fork, and downstream-only
re-execution. Final text alone is insufficient evidence.
