# Reproduce the Taiga steady-launch variants

Use the private Taiga archive at `1c2f9b549827c61bcd2d48b940b40bb042470472`.
`TAIGA` must point to `examples/Taiga` in that checkout. Use Python with NumPy,
SciPy and OpenCV (`opencv-python-headless` is sufficient), Bun, and Rust with the
`wasm32-unknown-unknown` target. From the modern KexEdit root:

```bash
set -euo pipefail
export OPENBLAS_NUM_THREADS=1
archive=$(realpath "$TAIGA")
work=$(mktemp -d)
mkdir "$work/guides"
e=src/authoring/rust/examples
cargo build --locked --release --manifest-path src/authoring/rust/Cargo.toml \
  --features motion --example guide_prefix
bin="$PWD/src/authoring/rust/target/release/examples/guide_prefix"

# The archived launch script reads its input and output via the archived viewer.
(cd "$archive/../.." && bun install --frozen-lockfile && bash scripts/build-view-wasm.sh)
(cd "$archive"
 for tag in A B; do
   cargo run --locked --release --manifest-path coast/Cargo.toml -- \
     "rides/$tag-full-prefix-comparison.kex" 3660 "$work/guides/$tag-free.kex" 0.0004 short-launch
 done)

python "$e/test_taiga_variants.py"
python "$e/taiga_variants.py" reproduce "$archive" "$work/guides" "$bin" "$work/run"
python "$e/taiga_variants.py" compare "$archive" "$bin" "$work/run"
cargo test --locked --manifest-path src/authoring/rust/Cargo.toml --features motion --test geometry_to_force
```

If the guides and builds already exist, use a new output directory for
`reproduce`. It maps the historical seed and 349 fit pairs onto A-free, runs
one Rust fit and inserts its v6 force spans into both guides. Each keeps its
own speed lane (free coasts and explicit transport, launch and braking)
and its own motion from brake entry. `pulse/` holds the rides
before calibration and the shared control keys. The unmodified `pov/launch.py`
retimes the end of transport and drives the launch in `steady/`. No archived
fitter runs. Use only outputs from a successful run.

`compare` can be rerun on those saved files. Only this command reads the
accepted rides and controls and scores the reserved pairs. It remarches each
steady ride from its saved entry and uses the archive's survey projection at
0.425 m half-gauge. Rail allowances are +5 mm P95 and +10 mm worst per section
and split, against unrounded accepted scores. Replay checks use a strict
1e-6 m/s launch-speed limit, inclusive 1e-5 component limit at the seam and
from brake entry, and strict 1 mm position closure. After final transport is
retimed, compare by tick against the corresponding steady accepted ride, not
against the unretimed guide. The reserved pairs are regression evidence, not
blind validation. Authored force and roll rates are measured on `pulse/`, not
across the calibrated change in quantity at tick 182.
