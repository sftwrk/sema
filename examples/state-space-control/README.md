# State-space control

An executable, deterministic two-state double-integrator example. No model provider, hardware driver, network service or learned controller is required.

## Run

From this directory with the built SEMA CLI on PATH:

```sh
sema check .
SEMA_STRICT=1 sema run .
SEMA_STRICT=1 sema run . --vm
sema assure . --grade silver
```

`main` returns the actual determinant, sample period, initial/one-step/final states, initial output and full trajectory. It also prints a compact numerical summary. The assurance suite has eight hard consumer tests, not soft monitoring clauses.

## Model and gates

The sampled model is $x_{k+1}=Ax_k+Bu_k$, $y_k=Cx_k+Du_k$, with state `[position, velocity]`, one acceleration input and one position output. `double_integrator(dt)` constructs consistent A/B coefficients from the positive sample period in seconds. For `dt=0.1`, A=`[[1,0.1],[0,1]]`, B=`[[0.005],[0.1]]`, C=`[[1,0]]` and D=`[[0]]`.

Explicit construction invariants enforce the matrix shapes and positive period. State/output edges reject incompatible vectors before broadcasting can change the model. `closed_loop` admits 0–10,000 steps and requires `abs(det([B, AB])) > 1e-6`. That threshold is an explicit numerical conditioning gate for this fixed normalized example, not a universal controllability theorem.

Feedback is `u = -2*position - 1.5*velocity`. With `[1,0]` initially and 40 steps at 0.1 s, the independently evaluated closed-loop matrix `[[0.99,0.0925],[-0.2,0.85]]` yields position `-0.011878882161811134` and velocity `0.07942831758876097`. The program enforces the final 0.1 bounds; permanent tests additionally check the exact numerical reference, one-step `[0.99,-0.2]`, output1, determinant-0.001, zero-input evolution, zero-iteration preservation and rejected conditioning/shape/period/iteration boundaries. Trajectory accumulation uses append rather than repeated whole-list copying.

## Evidence limits

Parent verification exercised clean project-mode check, strict tree and VM-requested executions, and silver8/8 on an isolated source-only copy. VM-requested execution reports one bytecode call and explicit interpreter fallbacks for hard-contract functions; it is not an all-bytecode or throughput claim. This is numerical example evidence, not hardware safety, identified-plant validity, optimal-control design or formal stability verification.
