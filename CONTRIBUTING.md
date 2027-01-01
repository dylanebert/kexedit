# Contributing

This guide covers changing and testing KexEdit. To try it first, [solve a ride](README.md#quick-start).

## Authoring a ride

For new, imported and reconstructed rides, check the saved controls before judging the replay.

- **Edit one target.** Give each transition its own span in its lane. Moving a target changes the adjoining transitions without moving neighboring targets. Preserve both ends of a hold. A single curve for a sequence and a key per tick both lose this edit
- **Check every coast.** In `kexedit get`, verify that speed is `free` from release to brake entry. On import, only an active speed override authorizes a target, not a stored velocity key. In a reconstruction, prescribe speed only where hardware controls it. Compare measured speed with `trace` rather than prescribing it to fix a mismatch

## Where to look

| Change | Start here |
| --- | --- |
| Motion and placement | [Rust kernel](src/trajectory/kernel), [solver checks](docs/solver-correctness.md) |
| Saved rides and commands | [Authoring crate](src/authoring/rust), [CLI](src/authoring/rust/src/bin/kexedit), [contract examples](docs/cli-contract.md) |
| Track assembly | [Blitz](src/track/blitz.ts) |
| Headless runtime | [Solve](src/authoring/rust/src/bin/kexedit-solve.rs), [track](src/track/kexedit-blitz.ts), [package](#headless-runtime) |
| Browser viewer | [App](src/App.svelte), [scene](src/world.ts), [timeline](src/timeline) |
| Blender Path | [Extension and checks](blender/README.md) |

## Layout

KexEdit is a Vite and Svelte app using Shallot as a library. The project owns `index.html` and `vite.config.ts`; `View.svelte` imports the plugins it runs. The view pane owns the one canvas: `View.svelte` starts Shallot when it mounts and disposes the app when it unmounts. There is one canvas, one engine and no iframe.

The viewer and headless capture use `src/authoring/view-wasm.ts` to read the Rust solver’s publication from unshared WASM memory. The native CLI calls the same Rust core directly. `src/ride.ts` attaches results to world entities, `src/playback.ts` advances transport, and `src/world.ts` composes the scene. Car placement and path drawing live in `src/presentation.ts` and `src/path/view.ts`; the UI bridge lives in `src/transport.ts`. Presentation reads motion outputs, never writes them. Pass a `TrainDisplay` as the third argument to `editorWorld` to override the fallback train.

`src/path/path.ts` defines the derived spatial artifact. Its frame is Shallot's: right-handed, `-Z` forward, `+Y` up, `+X` right. A rotation is a unit quaternion stored `(x, y, z, w)`; roll is derived, never stored. Strides and WGSL structs come from the typegpu schemas, never typed by hand. Check physics against analytic fixtures or independent integration, not the march's own arithmetic.

Chrome and canvas are not page content: no text selection, tap highlight, drag, long-press callout or keyboard focus. Passive chrome uses the default cursor. Editor bindings own keyboard access. Enabled text fields, including readonly fields, retain focus and selection; other copyable content, such as diagnostics, retains selection.

## Native CLI

The [executable examples](docs/cli-contract.md) specify the native CLI. `solve`, `trace`, `sample` and `observe` print one full-precision text result for both people and scripts. Keep the same format for files and live targets, terminals and pipes. `get`, `apply` and `undo` print reusable JSON documents or operations.

From the checkout, build and link the command into a directory on your `PATH`:

```bash
bash scripts/build-native-cli.sh
ln -s "$PWD/bin/kexedit" ~/.local/bin/kexedit
kexedit --help
```

Rebuild after Rust changes. The link follows that checkout; use `bin/kexedit` in another worktree. Ride and output paths are relative to the caller.

`bun run kexedit` asks Cargo to refresh the binary before each invocation. Use `bun run --silent kexedit` to suppress Bun’s script echo. Hosting a ride, connecting with `--target` and capturing a view require Unix.

## Commands

For browser development and capture, install Bun and Cargo, then run `bun install --frozen-lockfile` and `rustup target add wasm32-unknown-unknown`. `dev` and `build` compile the viewer module at startup. Run `bun run build:view` after Rust changes or before direct capture and GPU tests on a fresh checkout.

```bash
bun run dev             # vite
bun run build           # vite build
bun run test            # cheap and headless GPU tiers
bun check               # TypeScript
bun run typecheck       # Svelte diagnostics
kexedit solve src/authoring/first-drop.kex # scene-free motion
```

### Check the local Blood candidate (Linux x64)

Rust remains the default. With the project dependencies, Blood, Clang, `wasm-ld` (or `BLOOD_WASM_LD` set to its path), Python 3, Dawn and Playwright Chromium installed, run `bash checks.sh blood`. This builds and tests the CLI, viewer, headless solver and unpacked Blender worker without packaging or installing them. It also exercises capture and Chromium host follow.

For individual commands select the same core for both build and use:

```bash
export KEXEDIT_CORE=blood
bun run kexedit solve src/authoring/first-drop.kex
bun run build                 # or bun run dev
bash checks.sh run blood-workers
.artifacts/blood/kexedit-solve --preview < src/authoring/first-drop.kex
unset KEXEDIT_CORE
```

`bin/kexedit` runs the last selected build without rebuilding. The candidate uses `.artifacts/blood/` for native products and the built editor, and `src/authoring/viewer/target/` for WASM. Rebuild after Blood edits. For qualification, avoid the Clang 23.1.5 loop-vectorization bug. Pin both compilers: `BLOOD_CC` selects Clang, but `wasm-ld` runs ThinLTO. The default Rust linker may use a different LLVM major.

For example, with verified Arch `clang22`, `compiler-rt22` and `llvm22-libs` packages extracted together under `.artifacts/llvm22` and Rust 1.98.1 installed, run in a fresh Bash shell:

```bash
lib=$PWD/.artifacts/llvm22/usr/lib
export LD_LIBRARY_PATH=$lib BLOOD_CC=$lib/llvm22/bin/clang-22
export BLOOD_WASM_LD=$(rustc +1.98.1 --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld/wasm-ld
"$BLOOD_CC" --version; "$BLOOD_WASM_LD" --version  # both 22.1.8
export PLAYWRIGHT_BROWSERS_PATH=${PLAYWRIGHT_BROWSERS_PATH:-$HOME/.cache/ms-playwright}
export XDG_CACHE_HOME=$(mktemp -d "$PWD/.artifacts/qualification.XXXXXX")
export BLOOD_OBJ_CACHE=0 BLOOD_NO_VERDICT_CACHE=1 BLOOD_TEST_CC=clang
(cd src && blood test --release --engine native)
KEXEDIT_BLOOD=1 bun test ./tests/resolved-march/{targets,path}.check.ts \
  ./oracle/rust-core/{policy-targets,publication-targets,publication-validation,observation-native,observation-displaced}.check.ts
bash checks.sh blood
```

To rehearse both Linux archives without publishing, run `KEXEDIT_CORE=blood bash scripts/package-release.sh .artifacts/blood-packages --runtime` with a new output directory. Use the [runtime prerequisites](#headless-runtime), `zip`, `unzip`, GNU binutils and the Blood distribution with its notices. Build the local candidate first to cache Blood dependencies. The static solver uses only the musl startup files and libc from the Rust target. For Path alone, omit `--runtime`; it needs neither Node nor Rust.

A failed scratch allocation leaves existing rides usable. A WASM trap invalidates every live publication on that reader. Reopen the saved text before querying it again; already copied streams and prepared observations survive.

`kex_ride_v1_solve` borrows input only during the call. Each non-null handle owns its JSON and pose bytes, including error responses. Threads may read concurrently. After the last read, call `kex_ride_v1_free` once on any thread.

### Edit a ride

With the [native CLI](#native-cli) on your `PATH`, use `kexedit --help` to list commands and `kexedit apply --help` for edit syntax. In modern `.kex` files, the optional `"kex": 1` marks the file revision. `version` selects the motion schema (1–6). Only v5 supports `apply` and `undo`.

To keep a converted copy of a legacy ride, run `kexedit get legacy.kex > copy.kex`. Check stderr for omitted sections. The result uses [v6 samples](#save-manual-samples).

To try a v5 edit, copy a fixture first:

```bash
dir=$(mktemp -d)
ride=$dir/ride.kex
cp src/authoring/first-drop.kex "$ride"
ops='[{"p":["initialLanes","yaw","value"],"od":0,"oi":0.25}]'
kexedit apply "$ride" "$ops" > "$dir/inverse.json"
kexedit sample "$ride" 0
kexedit undo "$ride" --ops-file "$dir/inverse.json"
```

`apply` prints the inverse op list; `undo` prints the restored document. An op with a mismatched old value refuses the whole edit. `sample` reads the inputs for a step without solving. `observe` reads the motion arriving at a tick. `trace` lists all retained ticks, including stationary ones. Saving an edit does not prove feasibility: read the verdict with `solve` or `trace`. See the [contract examples](docs/cli-contract.md) for timing, offsets and exit codes.

To share a ride between CLI clients, start `kexedit host "$ride" --target "$dir/ride.sock"` in one shell. In another, replace the ride path with `--target SOCKET`, for example `kexedit get --target "$dir/ride.sock"`. The host writes the ride and keeps undo history in memory; host `undo` takes no inverse argument. It completes one operation before starting another. A client disconnect does not stop it. If a mutation reports `outcome_unknown`, read the current document before deciding what to do; the client does not resend it.

Stop with `kexedit stop --target "$dir/ride.sock"`. The host creates an owner-only socket, refuses existing endpoints and excludes other KexEdit writers for its ride. Do not edit the file out of band while the host owns it. After forced termination, confirm the owner is gone before removing any leftover socket or `RIDE.kexedit-lock` directory.

### Save manual samples

Set the entry speed in `initial.speed`. The v5
[first-drop](src/authoring/first-drop.kex) uses `"energy":{"kind":"free"}`
with no speed lane. In v6, mark each coast explicitly:

```json
{
  "kex": 1,
  "version": 6,
  "length": 2,
  "initial": {"position":[0,0,0],"rotation":[0,0,0,1],"speed":6},
  "constants": {"g":9.81,"heartToCom":0,"mass":500,"friction":0,"drag":0},
  "lanes": {
    "pitch": [{"start":0,"end":2,"quantity":"pitchRadPerSecond","values":[0.1,0.2]}],
    "yaw": [{"start":0,"end":2,"quantity":"yawRadPerSecond","values":[0,0]}],
    "roll": [{"start":0,"end":2,"quantity":"rollRadPerSecond","values":[0,0]}],
    "speed": [{"start":0,"end":2,"quantity":"free"}]
  }
}
```

Each v6 lane must cover `[0, length)` without gaps or overlaps. Numeric regions
have one value per tick at 100 Hz; `free` has no `values` and does not mean zero
speed. Rates use local +X, +Y, and −Z for pitch, yaw, and roll, respectively.
Each `speedMps` region needs an explicit `accelerationLimit` in m/s² (one
number or one per tick). A v6 speed lane can
mix those regions with free coasts; a missing region does not become a coast.
Edit v6 samples in the saved JSON and check with `sample` and `solve`. Stop a
read-only v6 host before editing its file.

Speed and distance refer to the heartline. For free motion, set `constants.heartToRail` to the signed offset in meters from the heart to the rail midpoint along local +Y (e.g. `-1.2` for rails 1.2 m below the heart). Rolling loss then uses rail midpoint travel. Omit it to retain heartline travel. `heartToCom` sets the center of mass independently.

### Save a viewer train

On v5 and v6 rides, set `extensions["kexedit.viewer"].train`. Create missing objects without replacing sibling keys. For nine identical cars:

```json
{
  "extensions": {
    "kexedit.viewer": {
      "train": { "cars": 9, "carLength": 2.2, "gap": 0.25, "wheelbase": 1.8 }
    }
  }
}
```

`cars` must be an integer from 1 to 128. Dimensions are in meters and default to the values shown. Length and wheelbase must be positive; the gap may be zero. A missing or invalid train uses the fallback. The override changes neither the solve nor the rider camera.

### Watch a hosted ride in the browser

On Unix, complete the [browser setup](#commands) and [copy a ride](#edit-a-ride) to set `$ride` and `$dir`. Then build the viewer and start the host:

```bash
bun run build
kexedit host "$ride" --target "$dir/ride.sock" --view
```

The host prints a private, single-use loopback URL and opens it in your default browser. Keep the URL private. The editor removes the token from the address bar and exchanges it for a session credential stored in that tab for the host's origin. Reloading the tab keeps the session. If you close the tab, restart the host to get a new URL. Add `--no-open` to print it without launching a browser. The editor follows committed CLI edits and undo without reloading and does not write to the ride. Without a host URL, the editor starts empty. Use `stop --target` as above to close both listeners.

### Capture the 3D view without a browser

On Unix, follow the [capture setup](#commands) and run `bun run build:view`. Run `kexedit capture "$ride" --output "$dir/drop.png"`, or replace `"$ride"` with `--target SOCKET`. Capture opens the editor's 3D view in Dawn and frames the solved path. It writes a PNG and prints its path, dimensions and camera pose as JSON. The timeline is not drawn; use `get` or `sample` to read its content. An existing output file is kept unless you pass `--replace`.

## Tests

- `bun run test` builds the native CLI and viewer WASM, then runs cheap and GPU checks. Raw `bun test` does not build either artifact. Use `bash checks.sh run gpu` to build and run just the GPU tier
- `bash checks.sh run native-cli` checks the executable file and session contract, including pinned canonical documents, edit and undo bytes, samples and refusal streams
- `bash checks.sh run native-presentation` checks the native host’s HTTP guards, GPU capture and browser follow. When `gpu` or `browser` runs in the same invocation, that tier covers the corresponding presentation check
- Run cheap checks alone with `bun run test --path-ignore-patterns '**/*.gpu.test.ts'`, or Dawn checks with `bun test src/view.gpu.test.ts src/authoring/capture.gpu.test.ts`; missing adapters fail rather than skip
- After `bunx playwright install chromium`, `bunx playwright test --workers=1` builds the native CLI and editor, then checks stepped presentation, interaction and lifecycle
- `bash pre-land.sh BASE` checks committed changes since the merge base with the landing branch (default: configured upstream). An unclassified path adds selector contracts and static diagnostics. Without a usable base it runs all routine checks, including kernel and authoring Rust. If both revisions resolve but the diff or selector fails, pre-land stops
- Rust release checks need Cargo and `wasm32-unknown-unknown` for the default toolchain. The kernel checks build native and unshared WASM oracle artifacts; `view-wasm` builds and tests the viewer binding.
- `bash checks.sh plan --hosted BASE HEAD` selects Linux and Windows checks for pushes and pull requests. Windows tests run the `.exe` directly for file operations and use Chromium for editor interaction
- macOS is opt-in. Run `gh workflow run test.yml --ref <branch> -f mac_only=true` for the Mac native CLI, Unix sessions, Dawn PNG capture and Chromium editor interaction and live updates. This dispatch runs no other platform
- Check the adapter and granted capabilities in the rendering job’s log. Dawn capture and Chromium can use different devices on the same runner. Headless checks do not establish real Safari behavior or physical display quality
- Compare the routine plan (`bash checks.sh plan-local BASE HEAD`) with qualification (`bash checks.sh plan BASE HEAD`). Routine kernel edits run Rust unit tests and the three named native/WASM release suites for [resolved motion, policy, and publication](docs/solver-correctness.md). Routine authoring Rust edits run unit tests; editor changes run static diagnostics. Adding a qualification consumer does not add a routine check.
- Use `bash checks.sh run TIER ...` for the specific integration behavior under test, such as saved rides, browser interaction or Blender packaging. Reserve `bash pre-land.sh --full` for release rehearsal
- Aim for 20 s or less on a warm Omarchy checkout. Before widening pre-land, compare plans for the same affected edit, an unfamiliar path and both together. Time the whole affected route with a changed input and warm dependencies. Name the failure that cannot wait for CI. The budget guides which checks block landing, not whether a run passes

## Headless runtime

Use the runtime for integrations that need the solved path or track geometry without the browser. The helpers read one file from stdin and write JSON to stdout. The [packaged example](scripts/smoke-runtime.py) runs them together.

- `kexedit-solve --import` converts a legacy ride to sampled v6 JSON. Check stderr for omitted sections and approximations. For revision 5 rides with one time-keyed free coast between straight drives and a closing bridge, the importer can refit curves, timing and friction. Other layouts may preserve commands but miss the path. Compare the result in track order with the original application's NoLimits 2 export, not just the endpoint
- `kexedit-solve --preview` reads a saved ride and returns the verdict and solved path. Check `end` before using a partial result. Omit `--preview` to include ticks and car poses
- `kexedit-blitz` reads `ticks` and `end` from the full solve. Pass the ride’s `constants.heartToRail` when set. The response contains frames, wall profiles, meshes and part placements

Build on Linux x64 with glibc, macOS arm64, or Windows x64 with the MSVC Rust toolchain. Install the [project dependencies](#shallot), Python 3.11 or newer, and the official Node.js distribution named by `bash scripts/package-runtime.sh --help`. Put its executable on `PATH` without moving it out of the distribution directory. Run `rustup component add rust-docs rust-src`; on Linux also run `rustup target add x86_64-unknown-linux-musl`. Build into a new directory with `bash scripts/package-runtime.sh build-runtime` (on Windows, `python -B scripts/package-runtime.py build-runtime`). Windows needs the Windows SDK's `signtool` on `PATH` to strip the upstream signature from the Node.js template before embedding Blitz.

The output contains `SHA256SUMS` and one archive: `kexedit-runtime-linux-x64.tar.gz`, `kexedit-runtime-macos-arm64.tar.gz`, or `kexedit-runtime-windows-x64.zip`. Each archive contains only the two helpers (`.exe` on Windows) and `THIRD_PARTY_NOTICES.txt` at its root. macOS Blitz is ad hoc signed, not notarized; the Windows binaries are not release-signed.

To check Windows on a draft branch without publishing, dispatch `gh workflow run test.yml --ref <branch> -f windows_runtime_only=true`. Download `kexedit-runtime-windows-x64` from that run. Another repository can call `dylanebert/kexedit/.github/workflows/test.yml@<commit-sha>` with `windows_runtime_only: true` and download the artifact within its own run.

Bun bundles the track code. Node.js packages it as a standalone executable. Consumers need neither tool installed. The Linux x64 track helper needs `libatomic.so.1` and symbols through `GLIBC_2.28` and `GLIBCXX_3.4.21`. These are binary requirements, not a list of tested distributions. Use these archives for joint development. For the published Linux runtime, pin the KexEdit release tag and the archive’s SHA-256 from `SHA256SUMS`.

## Releases

`main` carries the next unpublished version in `package.json`. A push of the matching `v<version>` tag runs the full checks and packages the Blender Path extension and headless runtime for Linux x64 before creating a GitHub Release. `-next.N` releases are prereleases and never Latest; stable releases are Latest. Advance the version on `main` after publishing. The release attaches `kexedit_path.zip`, `kexedit-runtime-linux-x64.tar.gz` and `SHA256SUMS`; it does not publish to npm or package the editor separately.

To rehearse on GitHub, run the `release` workflow manually on the candidate ref. It runs the same qualification and packaging as a tag push but uploads only a workflow artifact, even when dispatched on a tag. Publication requires Linux and Windows qualification and the Linux x64 package job. Neither a rehearsal nor a tag requests a Mac runner. The package job verifies the official Blender archive checksum and checks the release zip in background Blender and an isolated Xvfb viewport. A green push or Mac-only run does not qualify a release.

Pushes and pull requests run the [package checks](.github/actions/check-packages/action.yml) for affected Linux x64 archives without publishing:

- `bash checks.sh run runtime-package` builds the [runtime](#headless-runtime) and exercises preview, full solve and Blitz from the extracted archive without tools on `PATH`
- `bash checks.sh run blender-package` checks the Path ZIP, manifest, file follower and checksum without launching Blender. It requires Cargo with the toolchain’s notices (`rustup component add rust-docs rust-src`), Python 3.11 or newer, `zip` and `unzip`
- `blender-viewport` installs Path on an isolated display in CI and uses the CLI from the same ZIP

For a local release rehearsal on Linux x64, install the project dependencies and test prerequisites, then run `bash tests/release-mode.sh && bash pre-land.sh --full`. The full run checks Path only at the packaging step. With the [runtime prerequisites](#headless-runtime) installed, run `bash scripts/package-release.sh release --runtime` to check both archives and their digests in a new `release/` directory.

For in-Blender checks of the packaged extension, see [Blender build and check](blender/README.md#build-and-check-from-the-repository-root).

## Shallot

`bun install --frozen-lockfile` reproduces the published dependencies in `package.json` and `bun.lock`. Links and packed tarballs are temporary local iteration tools, never committed dependencies. Vite runs the project's own config with `svelte()` and `shallot()`; do not add a second TypeGPU plugin or Shallot/typegpu-specific optimization or dedupe settings.
