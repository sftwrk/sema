# AutoGen arithmetic-agent parity

This bounded W5 fixture executes official Microsoft AutoGen and compares its
canonical transcript/result state with Sema tree and VM execution.

The oracle is pinned to `autogen-agentchat==0.7.5`, `autogen-core==0.7.5`, and
`autogen-ext==0.7.5`. It uses real `AssistantAgent` and `SelectorGroupChat`
objects, an explicit `selector_func`, resettable `ReplayChatCompletionClient`
instances, `save_state()`, `load_state()`, and `reset()`. No network or live LLM
is involved. A missing package or version drift is a test failure.

## Contract

- Python-compatible floor division for `(7,3)`, `(-7,3)`, `(7,-3)`,
  `(-7,-3)`, and `(0,5)`.
- `5 // 0` becomes typed `ZeroDivisionError` data; no numeric answer is
  fabricated.
- Exactly `user -> solver -> verifier`, at most three messages and two model
  calls per completed run.
- The uninterrupted transcript equals a team stopped after two messages,
  JSON-round-tripped through `save_state()`, loaded into a fresh team, and
  resumed.
- `team.reset()` plus reset scripted clients reproduces a fresh run.
- Sema serializes its typed `TeamState` with `json.dumps`, decodes it with
  `json.loads`, validates every request/outcome/message field, and reconstructs
  fresh values before the verifier continues. Reset consumes the completed
  `UsedTeam`, increments its generation, clears messages, and only then reruns.
- Success/failure is an `OutcomeKind` enum with mutually exclusive optional
  value/error payloads. Message counts, model-call counts, equality flags, and
  resume-duplicate counts are derived from observed execution data.
- The Rust gate gives each oracle attempt 15 seconds and rejects stdout or
  stderr above 1 MiB before parsing. This is an executable state-model parity
  slice, not a claim that Sema has a generic AutoGen-state importer.

## Run

```sh
uv venv ~/.cache/sema-autogen-oracle/venv
uv pip install --python ~/.cache/sema-autogen-oracle/venv/bin/python3 \
  autogen-agentchat==0.7.5 autogen-core==0.7.5 autogen-ext==0.7.5
export SEMA_AUTOGEN_PYTHON=~/.cache/sema-autogen-oracle/venv/bin/python3
cargo test -q -p sema-runtime --test autogen_parity -- --nocapture
sema check examples/autogen-arithmetic-agent
SEMA_STRICT=1 sema run examples/autogen-arithmetic-agent
sema assure examples/autogen-arithmetic-agent --grade silver
```

The gate searches no interpreter it was not given: `SEMA_AUTOGEN_PYTHON`, then
`SEMA_PYTHON`, and nothing else. Point either at an interpreter carrying those
three exact pins. With neither set the parity test skips and prints the cause;
with one set but unusable it fails loudly, naming the interpreter, the variable
that selected it, and the Python error. `SEMA_REQUIRE_PYTHON_PARITY=1` — which
the release gate exports — turns the skip itself into a failure.
