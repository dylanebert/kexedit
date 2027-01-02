# Motion policy fixtures

From the repository root:

```sh
timeout 60s bun test ./oracle/rust-core/policy-targets.check.ts
```

Native and standalone WASM check the trace adapter’s rate columns with a
banked force input, plus force refusals and geometry diagnostics. The native CLI document
check distinguishes nonfinite evaluation errors from finite physical verdicts.

To check the trace adapter, temporarily set `rows[2]` to `0.0` in the
`UnsatisfiableSpeedMagnitude` branch of `pkg/traces/trace.blood` and run:

```sh
timeout 10s bun test ./oracle/rust-core/policy-targets.check.ts -t 'geometry to free forces'
```

Both targets must fail at `refusal.tick` with `expected 3, got 0`. Restore the tick before
the wider check.

`free-prefix.json` records unpacked histories and refusals from `policies.run`
at reference pin `bcadf86277e53c6a4e93072bcd96c33810129f5c`, captured before the
Rust port. `"-0"` preserves signed zero. Matching the pin alone does not prove
energy balance. For independent per-tick and cumulative work through the first
stall in both directions, see [checkRollWork](../../pkg/traces/coast.blood#L96).

`level rolling work and zero-speed root` checks straight rolling loss on the
heartline and rail, in both directions. Its control keeps the successful
verdict but substitutes the lossless end speed; each target must fail at `work`.

`bash checks.sh run blood-core` runs the force arc, force floor, ramp,
capture, cruise guard and helix checks in
`pkg/traces/launch.blood` and the independent Coulomb threshold and falling-COM
checks in `pkg/traces/coast.blood` on native and WASM.
The middle friction value in the Coulomb check still permits forward motion. Rounding the load
before subtracting its work can turn it into a false stall.
