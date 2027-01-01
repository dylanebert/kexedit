# Pre-cutover measurements · fbaf7bc

Blood had lower median solve latency on both rides at all three production boundaries. On Taiga the native reader saved 3.12 ms, including about 2.22 ms opening the file in memory. The largest regression was building the viewer from empty caches (+4.98 s). Taiga also used more memory in both targets.

## Release runtime

Milliseconds, median [min–max] of 20 per cell, alternating first engine each pair. Linux x86-64, Ryzen 9 5900X, CPU 2 via taskset, shared desktop, no frequency or sibling isolation. Warmups per engine: six library calls, 16 viewer calls, two fresh CLI processes. No outliers removed.

| Ride / boundary | Rust | Blood |
|---|---:|---:|
| first-drop · Blender reader | 0.217 [0.213–0.225] | 0.163 [0.161–0.170] |
| first-drop · viewer WASM | 0.353 [0.342–2.850] | 0.307 [0.280–1.154] |
| first-drop · native CLI | 0.991 [0.967–1.022] | 0.763 [0.748–0.805] |
| Taiga · Blender reader | 7.306 [7.131–7.446] | 4.185 [4.136–4.251] |
| Taiga · viewer WASM | 9.985 [9.779–10.948] | 7.732 [7.609–9.106] |
| Taiga · native CLI | 9.807 [9.587–10.069] | 6.121 [5.979–6.344] |

- Native reader: Python 3.14.10 ctypes `kex_ride_v1_solve` on resident bytes through owned metadata and poses, including FFI. Viewer: Node 26.13.1 `view_solve` on staged bytes through publication, including the JS call. Both exclude module loading, stream inspection and disposal. These publish different products; compare across columns, not rows
- CLI: Python subprocess launch through `kexedit solve FILE`, reading the actual file with warm OS cache, draining stdout and waiting for exit. Not a shell wrapper, editor session or Blender launch
- Each result had to complete at 650 or 9646 ticks with the expected packed distance. Checked full CLI stdout, reader metadata and hashed poses, and hashed viewer header, ticks, path and lanes for same-engine repeatability. Viewer digests differ between engines. Changing the expected tick to 649 failed; changing the rate to 101 Hz in both libraries gave 156.58548 instead of 159.58270 m and the reader guard rejected the altered result. Execution evidence only, not physics validation or byte parity

### Native reader attribution

Separate instrumented copies, process CPU ms from Linux `clock()` (1 µs units), same order and sample counts. The resolved prefix is the nearest shared solver boundary, **not pure integration**. Rust packs rows during `publication::publish`; Blood keeps accepted states and packs afterward. Blood resolution took 2.5× as long on Taiga, costing 0.087 ms. The later publication saving was larger.

| Stage | first-drop Rust | first-drop Blood | Taiga Rust | Taiga Blood |
|---|---:|---:|---:|---:|
| Decode and open | .017 [.015–.019] | .0145 [.013–.017] | 4.410 [4.344–4.469] | 2.192 [2.156–2.269] |
| Resolve to intents | .007 [.006–.008] | .012 [.012–.016] | .056 [.055–.057] | .143 [.140–.146] |
| `evaluate_prefix` | .120 [.119–.121] | .105 [.104–.106] | 1.774 [1.764–1.791] | 1.530 [1.512–1.537] |
| Remaining execution through path | .0685 [.068–.070] | .028 [.027–.031] | .784 [.776–.804] | .268 [.263–.276] |

`build.py stages` brackets Rust `motion::evaluate_prefix` inside `evaluate` and expands Blood `saved.solve_ride` at the call site. Rust's last interval includes returning from `saved.solve`; Blood's includes publishing rows and constructing the path. Both stop before transition metadata and handle assembly. Checked decoded metadata minus marks and pose digest against uninstrumented builds. Do not subtract these CPU medians from wall time to estimate FFI. No isolated WASM march, equivalent Rust restart-chunk edits in Blood, browser rendering, or worker measurement. The [Rust benchmark](../rust-core/README.md) does not time these consumers.

## Memory and distribution

| Measurement | Rust | Blood |
|---|---:|---:|
| first-drop CLI peak KiB | 3744 [3580–3948] | 3388 [3288–3484] |
| Taiga CLI peak KiB | 6806 [6724–6980] | 7388 [7256–7516] |
| first-drop viewer pages | 18 → 22 → 22 | 17 → 20 → 22 |
| Taiga viewer pages | 18 → 96 → 96 | 17 → 104 → 105 |

CLI peaks: separate `wait4` runs with the same stdout, 20 each, not combined Python/library RSS. Viewer: fresh instance per ride, 64 KiB pages at instantiation, after first free, after second free. No further growth through 36 cycles. Taiga retained 576 KiB more linear capacity with Blood. Capacity does not measure live allocations, resident pages or leaks beyond this sequence.

| Bytes: as built / stripped / gzip-9 of stripped | Rust | Blood |
|---|---:|---:|
| CLI | 1752784 / 1413064 / 650662 | 1604056 / 1604056 / 766126 |
| Blender cdylib | 1090584 / 873272 / 429955 | 649376 / 649376 / 326374 |
| Viewer (as shipped / gzip-9) | 465054 / 183351 | 518336 / 206408 |

Native sizes use `strip` on copies, not the binaries timed. Blood's stripped CLI was 13.5% larger despite a smaller raw file. Viewer uses the project's build scripts without post-processing; gzip cost rose 23,057 bytes. Excludes system libraries and host assets.

## Build wall seconds

Fresh source copies, empty Cargo target and Blood XDG cache, installed toolchains and downloaded dependencies, warm filesystem, unpinned default parallelism. Then change the saved rate 100 → 101 Hz and rebuild the same release artifact with prior outputs. Rust release Cargo rebuilds affected crates; not forcing rustc incremental mode. No tests or CLI build included. Median [range], three native pairs and two viewer pairs (small samples); reverse order for the edit and alternate clean order. No changed-rate artifact used for performance.

| Artifact | Rust clean | Blood clean | Rust edit | Blood edit |
|---|---:|---:|---:|---:|
| Reader | 3.291 [3.243–3.321] | 4.662 [4.651–4.753] | 1.238 [1.225–1.239] | .759 [.759–.839] |
| Viewer | 4.234 [4.219–4.248] | 9.214 [9.155–9.273] | 1.877 [1.845–1.908] | .755 [.725–.785] |

Rust 1.99.1, Blood 0.0.28 de7e0ab5. Blood warns of a known Clang 23.1.5 loop-vectorization miscompile at O2/O3. Separate `--release --opt 0` builds matched both rides' Blood CLI stdout, parsed reader metadata, pose bytes and viewer stream digests. This does not clear the toolchain for other inputs or predict speeds on a fixed compiler.

## Reproduce from the project root

Run `git worktree add --detach ../kexedit-measure 703e4061450b5a2e476d504a4411db305a16bded` and `cd ../kexedit-measure`. That revision includes both measured implementations and the drivers. Use a fresh `.artifacts/r22`, the Rust WASM target and cached Cargo dependencies. Accepted `Taiga.kex` SHA-256: `51dd9640c7ca534858a327a08b84fc38188e8d41c127067e3c4e894618055a5c`.

```bash
out=$PWD/.artifacts/r22
mkdir -p "$out"
cp ~/kex/strategy/reconstruction/rides/taiga/Taiga.kex "$out/"
export BLOOD_WASM_LD=$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld/wasm-ld
args=(--offline --locked --release --manifest-path src/authoring/rust/Cargo.toml --target-dir "$out/r")
cargo rustc "${args[@]}" --features ffi --lib --crate-type cdylib
cargo build "${args[@]}" --features cli --bin kexedit
(cd src && blood build native --release --emit cdylib -o "$out/b.so" && blood build kexedit.main --release -o "$out/b")
KEXEDIT_VIEW=rust bash scripts/build-view-wasm.sh
KEXEDIT_VIEW=blood bash scripts/build-view-wasm.sh
bench=benchmarks/blood-core
cc "$bench/peak.c" -o "$out/peak"
python "$bench/build.py" stages
taskset -c 2 python -B "$bench/run.py" 20
```

For the compiler comparison, build from `src` with `--release --opt 0` for `native` and `kexedit.main` as above to `debug.so` and `debug` in `$out`, and `blood build viewer --release --opt 0 --emit cdylib --target wasm32-unknown-unknown -o "$out/debug.wasm"`. Run `taskset -c 2 python -B "$bench/run.py" 1 --baseline` from the root. For build samples run `python "$bench/build.py" 1` separately with IDs `1`, `2`, `3`, `view1`, `view2`; each ID needs a fresh directory. These are manual comparisons, not release gates.
