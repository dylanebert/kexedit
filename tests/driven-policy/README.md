# Motion policy fixtures

From the repository root:

```sh
timeout 60s bun test ./oracle/rust-core/policy-targets.check.ts
```

Native and standalone WASM check the trace adapter’s rate columns with a
banked force input, the COM offset with a banked coast, and the first refusal
tick for both energy and forces. The native CLI document check distinguishes
nonfinite evaluation errors from finite physical verdicts.

To check the trace adapter, temporarily set `rows[2]` to `0.0` in the
`UnsatisfiableSpeedMagnitude` branch of `pkg/traces/trace.blood` and run:

```sh
timeout 10s bun test ./oracle/rust-core/policy-targets.check.ts -t 'free climb'
```

Both targets must fail at `refusal.tick` with `expected 113, got 0`. Restore
the tick before the wider check.

[Free histories](../../pkg/traces/coast.blood) check grade, reversal and
refusal against analytic speeds and work. `checkRollWork` checks per-tick and
cumulative work through the first stall in both directions.

`level rolling work and zero-speed root` checks straight rolling loss on the
heartline and rail, in both directions. Its control keeps the successful
verdict but substitutes the lossless end speed; each target must fail at `work`.

`bash checks.sh run blood-core` runs the force arc, force floor, ramp,
capture, cruise guard and helix checks in
`pkg/traces/launch.blood` and the independent Coulomb threshold and falling-COM
checks in `pkg/traces/coast.blood` on native and WASM.
The middle friction value in the Coulomb check still permits forward motion. Rounding the load
before subtracting its work can turn it into a false stall.
