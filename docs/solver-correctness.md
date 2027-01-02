# What the solver checks establish

Agreement with a previous build verifies compatibility. To check the physics, compare the result with a prediction derived independently of the implementation. Choose the check for the quantity that could be wrong:

| Claim | Independent evidence | Limit |
|---|---|---|
| Resolved rates and acceleration produce the expected motion | [Native and unshared WASM release traces](../pkg/traces/trace.blood) check every full f64 state against straight, circular, accelerating-turn and helix solutions and a separate RK4 integration | The [absolute error bounds and convergence test](../oracle/rust-core/convergence.md) apply to their stated signals and durations, not every ride |
| Forces and losses have the intended signs, offsets and units | [Forward and reverse force arcs](../pkg/traces/launch.blood#L45) and [per-tick and cumulative work](../pkg/traces/coast.blood#L96) check the policy against independently calculated loads and energy changes | Energy balance verifies the chosen loss model, not its coefficients on a real train |
| A packed trajectory preserves the motion | [Publication checks](../pkg/traces/publication_trace.blood) compare rows with a quarter-roll solution and verify that failed publication leaves the destination untouched | Correct packing cannot establish the underlying equations |

The model advances one heartline point with prescribed offsets. It does not distribute the mass of a train across the track. The [low-speed force check](../pkg/traces/launch.blood#L96) measures a particular climb at 100 Hz, not a universal force-error guarantee. Claims about real trains require independent observations at the corresponding physical point.

## When changing the solver

Start with the smallest case that distinguishes the intended answer from a plausible wrong one. Derive its error allowance before comparing implementations. For example, an error proportional to the square of the timestep passes a second-order convergence check even if its magnitude is unacceptable. Check both magnitude and order.

For Blood, run `bash checks.sh run blood-core` with the [qualified toolchain](../CONTRIBUTING.md#check-the-core). The workspace tests exercise authoring and motion natively. The separate [trace package](../pkg/traces) calls production kinematics on both release targets for resolved motion, policy, publication, observation and [path geometry](../pkg/traces/path_trace.blood). The [saved-ride checks](../pkg/traces/ride.blood) start from documents and check binary64 inputs beyond refusal, capacity and the packed ticks and poses of a braking, rolling train. The [reader checks](../tests/resolved-march/ride.check.ts) cover tick layout, first diagnostics and serialized undo. Use `bash checks.sh blood` to check the product readers as well.

The viewer binding has a separate `view-wasm` tier. Ordinary `bun test` discovery does not run `*.check.ts`. A change to a pinned expectation needs independent evidence for the new answer; regenerating it from the candidate proves nothing about correctness.
