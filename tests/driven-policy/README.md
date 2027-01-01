# Motion policy fixtures

From the repository root:

```sh
timeout 60s bun test ./oracle/rust-core/policy-targets.check.ts
```

Native and standalone WASM check accepted inputs and states against independent
fixtures for straight motion, helices and force-driven circular arcs. They also
check exact force refusals and geometry diagnostics. The `accepted-input
perturbation` check changes the reduced acceleration at tick 2 without changing
the verdict. The native CLI document check distinguishes nonfinite evaluation
errors from finite physical verdicts.

For the force negative control, temporarily report `tick + 1` in the Blood
force refusal and run:

```sh
timeout 10s bun test ./oracle/rust-core/policy-targets.check.ts -t 'force refusal after accepted prefix'
```

It must fail at `refusal.tick` with `expected 1, got 2`. Restore the tick before
the wider check.

`free-prefix.json` records unpacked histories and refusals from `policies.run`
at reference pin `bcadf86277e53c6a4e93072bcd96c33810129f5c`, captured before the
Rust port. `"-0"` preserves signed zero. The banking cases also check independent
per-tick and cumulative work; matching the pin alone does not prove energy balance.

`level rolling work and zero-speed root` checks straight rolling loss on the
heartline and rail, in both directions. Its control keeps the successful
verdict but substitutes the lossless end speed; each target must fail at `work`.

The Coulomb threshold cases pin the Bun/Linux result at the threshold and
at its adjacent binary64 friction values. The lower neighbor must still
advance with positive speed. Run those cases alone with:

```sh
timeout 10s bun test ./oracle/rust-core/policy-targets.check.ts -t 'Coulomb threshold'
```

The adjacent values pin the behavior of this fixture, not a general error bound on free motion.
