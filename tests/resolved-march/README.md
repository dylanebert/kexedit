# Resolved-input release check

From the repository root, with Bun and the [Blood toolchain](../../CONTRIBUTING.md#check-the-core):

```sh
bun test ./tests/resolved-march/perturb.test.ts
bun test --timeout 10000 ./tests/resolved-march/targets.check.ts
```

The explicit `.check.ts` path keeps the Blood build out of ordinary Bun discovery. Native FFI and import-free, unshared WASM call the same [trace bridge](../../src/trajectory/traces). The bridge returns all nine f64 state fields at every tick, including tick zero, without policy resolution, packing or resampling.

Both targets receive the same input rows and must match each other at each tick. They must also independently pass the closed-form and RK4 bounds, so agreement on a shared solver defect is not sufficient. The varying-intent check applies the [absolute error budget](../../oracle/rust-core/convergence.md) at every prefix: replace duration with elapsed prefix time, retaining the full-fixture speed cap and numerical reserve. RK4 refinement and the independent midpoint cross-check cover the same prefixes. Convergence order is checked at the endpoint separately for each target.

To test that the analytic bound rejects a defect before target parity, add `2^-32` m to the first advanced Z position in `releaseTrace` after the target returns. Gate the mutation on `target === "native"`, then `target === "wasm"`. Run the release suite with `-t 'straight with an acceleration handoff'` for each variant. It must report the mutated target at `straight tick 1 position.z` with a zero bound; this perturbation is smaller than a binary32 ULP at that position.
