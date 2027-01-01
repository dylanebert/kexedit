# What the solver checks establish

Agreement with a previous build verifies compatibility. To check the physics, compare the result with a prediction derived independently of the implementation. Choose the check for the quantity that could be wrong:

| Claim | Independent evidence | Limit |
|---|---|---|
| Resolved rates and acceleration produce the expected motion | [Native and unshared WASM release traces](../tests/resolved-march/README.md) check every full f64 state against straight, circular, accelerating-turn and helix solutions and a separate RK4 integration | The [absolute error bounds and convergence test](../oracle/rust-core/convergence.md) apply to their stated signals and durations, not every ride |
| Forces and losses have the intended signs, offsets and units | [Banked force balance](../tests/driven-policy/forces.ts) and [per-tick and cumulative work](../tests/driven-policy/free.ts) check the policy against independently calculated loads and energy changes | Energy balance verifies the chosen loss model, not its coefficients on a real train |
| A packed trajectory preserves the motion | [Publication checks](../oracle/rust-core/publication-targets.check.ts) compare straight and quarter-roll rows with closed forms and packed words with the reference | Matching packed bytes cannot establish the underlying equations |

The model advances one heartline point with prescribed offsets. It does not distribute the mass of a train across the track. The [low-speed force check](../oracle/rust-core/policy-targets.check.ts) measures a particular climb at 100 Hz, not a universal force-error guarantee. Claims about real trains require independent observations at the corresponding physical point.

## When changing the solver

Start with the smallest case that distinguishes the intended answer from a plausible wrong one. Derive its error allowance before comparing implementations. For example, an error proportional to the square of the timestep passes a second-order convergence check even if its magnitude is unacceptable. Check both magnitude and order.

For Blood, run `bash checks.sh run blood-core` with the [qualified toolchain](../CONTRIBUTING.md#check-the-local-blood-candidate-linux-x64). The workspace tests exercise authoring and motion natively. The separate [trace package](../src/trajectory/traces) calls production kinematics on both release targets for resolved motion, policy, publication, observation and [path geometry](../tests/resolved-march/path.check.ts). The [saved-ride checks](../tests/resolved-march/ride.check.ts) also start from document bytes on both targets. They check first diagnostics, binary64 inputs beyond refusal, serialized undo, and the packed ticks and poses of a braking, rolling train. Use `bash checks.sh blood` to check the product readers as well.

For Rust kernel changes, `kernel-local` runs Rust unit tests and the [resolved motion](../tests/resolved-march/targets.check.ts), [policy](../oracle/rust-core/policy-targets.check.ts), and [publication](../oracle/rust-core/publication-targets.check.ts) release suites. Run `bash checks.sh run kernel-local` for that set, or `bash checks.sh run kernel` for wider kernel qualification. The viewer binding has a separate `view-wasm` tier. Ordinary `bun test` discovery does not run `*.check.ts`. A change to a pinned expectation needs independent evidence for the new answer; regenerating it from the candidate proves nothing about correctness.
