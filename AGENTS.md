<!-- harness:begin -->
# Engineering Agent Instructions

Applies to every agent session here and in template-derived repositories.

## Before deciding

- Inspect current code, tree, and effective runtime/config. Stale or unverified
  artifacts cannot override observed state or user-approved requirements.
- Query the CodeGraph MCP index first for structure, symbols, callers, and
  impact; explore by hand only what the index does not answer. The index
  persists across sessions — do not re-derive what it already knows.
- Use the `software-engineering` skill for every substantive task:
  requirements, architecture, implementation, debugging, or review. It loads
  automatically; never wait for a slash command.
- Derive before you ask. The repo, git history, the user's own sites, package
  registries, vendor docs and installed CLIs answer most factual questions.
  Before calling an external dependency blocking, check whether its CLI is
  authenticated and whether the account already holds what you need.

## While working

- Prefer the smallest correct change. Reuse native and existing capabilities
  before adding code, configuration, or dependencies. A datastore nothing
  queries, a service nothing calls, an endpoint nothing hits: build each when
  something needs it, so it never becomes the scope you delete later.
- Keep requirements and product decisions in the main conversation. Ask only
  questions whose answers change what you will build.
- Resolve root causes. Never suppress, work around, or defer an error to
  keep moving.
- Edit canonical sources; regenerate and verify derived outputs. Never
  hand-edit copies or assume config is effective.
- Re-scan shared state before mutations. Never revert, overwrite, or clean up
  work you did not make. Keep secrets out of commits, logs, and tool output.
- Follow the repo-wide service architecture standard (see the
  `software-engineering` skill's architecture reference): DTOs at API
  boundaries, data access behind DAOs/repositories, services communicate
  only through published APIs. Use repository-managed runtimes and commands;
  Python runs only through the project venv or a managed runner. Keep
  hermetic checks independent of ambient credentials and network.
- Configuration is centralized (see the skill's platform reference):
  committed non-secret env bases plus one gitignored secrets file whose keys
  are all listed in a committed example; no per-service env files, no
  environment literals in code.
- Infrastructure keeps three tiers (platform reference): leaf modules → one
  root stack → thin per-environment roots. Topology is declared data, secrets
  are injected, and generated config carries a drift check.
- A browser is always at hand: the `playwright` MCP server (Chrome for
  Testing, headless, no sign-in) for public and local pages. A first start
  installs it, and its tools follow within minutes; still missing, the
  person reconnects it (Claude: `/mcp`). Pages behind a sign-in: Claude in
  Chrome, in Chrome for Testing with its own profile, not the person's
  Chrome. When it reports no connection, run `make -f .harness/Makefile
  harness-chrome` (in the harness itself: `make harness-chrome`), retry,
  then ask (the person signs in there once).
- Delegate independent read-heavy work (exploration, research, review) to
  subagents; never run concurrent editing agents. Independently verify their
  claims. The current user request outranks stale hook or TODO work.

## Phases

Every change runs five phases in this order. A trivial change runs them
briefly; none is skipped or reordered.

1. Plan: restate the request, inspect, name the slices and the check that
   proves each, in the conversation. Ask now what only the user can decide.
2. Implement: per slice, failing test, smallest change, narrowest check
   (the slice's test files, never the test directory). No reviewer, no
   review reference, no static gates, no full suite, no whole-diff re-read,
   no gate-breaking proof until every slice is green.
3. Check: first prove each new gate: break what it guards, watch its
   narrowest test fail, restore. Then the static gates, once: lint, types,
   format, drift (the project's check command,
   `make -f .harness/Makefile harness-check-imported`).
4. Test: the full suite, once, after the last edit: finish every edit
   first, comments included, since a later one costs the whole run again.
   A command that runs gates and suite together (`make check`) covers
   both in one run.
5. Review: everything below, once, the `reviewer` last. Blocker/major
   findings get one short implement pass (per fix the test files it
   touches, never the whole suite), then check, test and the reviewer at
   most once more; minor findings are reported, not looped on.

After the merge, run `make -f .harness/Makefile harness-housekeeping` (in
the harness itself: `make harness-housekeeping`): merged worktrees and
branches go; report what its `report:` lines name, do not act on them.

## Before reporting done (review phase)

- Match proof to claim. Unit, fake, static, or upstream-smoke evidence is not
  integration, end-to-end, or live proof; name the tier and any limitation.
- A gate that has never been red is not yet evidence: each new one was
  broken once in the check phase, and the test phase's run shows it runs
  that test. Classify every unexpected failure or skip; never subtract a
  red baseline from completion evidence.
- Report ship-state separately from code-state. "Done" means a user can do the
  thing; a green build on a feature nobody can reach is a green build.
- Report only observed results of check and test. If something could not
  be verified, say exactly what and why.
- Invoke the `reviewer` subagent once per handoff of a non-trivial plan or
  change, never per slice: spawn it (Claude Task; omp task; Codex
  spawn_agent with task_name reviewer, fork_turns none and a message that
  starts "Follow .codex/agents/reviewer.toml"). Reviewing in your own
  context is not that review. Fix blocker/major findings and rerun it at
  most once.

## Learning

- When a user correction generalizes, update the scoped guidance: this file
  for universal behavior, the matching skill reference for workflow
  behavior. Do not persist one-off preferences.

## Communication

- Be extremely concise. Sacrifice grammar for the sake of concision.
<!-- harness:end -->
