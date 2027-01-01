# Historical Rust core benchmarks

Run these commands only in a detached checkout of the archived drivers:

```bash
git worktree add --detach ../kexedit-rust fe982e7beebc69039fe6f7cc5196c0ace9f6609c
cd ../kexedit-rust
bun install --frozen-lockfile
rustup target add wasm32-unknown-unknown
bash benchmarks/rust-core/check-release.sh
```

Both release drivers (native and standalone WASM) read inputs from `bun benchmarks/rust-core/generate.ts DIR`. The check rejects a no-op short edit on both targets. It checks fresh solve completion and changed poses, the first changed accepted rows, restart chunks and publication generations, plus header and packed-byte equality to fresh same-target output after edits and restoration. Direct edits cover rows 3500 and 2047. These are workload and execution checks, not physics validation.

For manual timing on an idle Linux host, choose an available CPU whose SMT sibling is idle (the historical runs used CPU 2):

```bash
taskset -c 2 bash benchmarks/rust-core/check-release.sh sample short-incremental
timeout 360s taskset -c 2 bash benchmarks/rust-core/check-release.sh measure > release.jsonl
python3 benchmarks/rust-core/budgets.py release.jsonl
```

Full solves time in-memory decoding through publication. Incremental cases time only input replacement and `pass` after setup. WASM times one scalar-argument call without copying results; both targets check results after timing. Single samples do not qualify budgets.

## Independent ride jobs

The optional worker probe uses Playwright's installed Chromium and the standalone Rust benchmark WASM. It does not use the viewer or a shared-memory kernel. Choose four available physical cores:

```bash
out=$(mktemp -d)
bash benchmarks/rust-core/check-workers.sh build "$out"
timeout 15s taskset -c 4-7 bash benchmarks/rust-core/check-workers.sh corrupt "$out"
timeout 180s taskset -c 4-7 bash benchmarks/rust-core/check-workers.sh measure "$out"
```

See the [historical baseline](BASELINE.md) for original reference and Rust measurements, their boundaries and budgets, and [worker results](BASELINE.md#independent-ride-jobs).
