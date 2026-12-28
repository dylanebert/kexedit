# Inspect a KexEdit ride in Blender 5.3 (Linux x64)

In **Edit → Preferences → Add-ons**, choose **Install from Disk** from the top-right menu and select `kexedit_path.zip`. Enable **KexEdit Path** if needed. The zip includes the solver; Blender needs no Bun installation.

In the 3D Viewport, press **N**, open the **KexEdit** tab, then **Open KexEdit Ride**. Choose a saved `.kex` or legacy `.ride.json`. Blender frames the first nonempty path unless you’re in camera view or the view is locked to an object or the 3D cursor. Later saves preserve your view.

To recenter the path, clear any object or cursor lock under **View → View Lock**, then click **Fit Path**. This exits camera view without moving the camera.

Leave **Show Overlays** on. Each Blender unit represents one meter: +Y forward, +Z up. The cream line follows the heartline. Blender’s active selection color (orange by default) marks the selected transition’s solved interval on that line. It does not mark the motion after the interval; an entirely unsolved interval has no highlight. Zoom in to inspect the train’s frame: red ticks point right and green ticks point up.

In Object Mode, select the Plain Axes anchor in the viewport or Outliner. For an editable v5 ride, use **G** to move the starting frame, **R** to rotate it, or **R**, **R** for trackball rotation. Confirm to save and re-solve with gravity unchanged; **Esc** cancels without saving. Blender Undo restores the pose unless another client has saved the ride since the Blender edit. The heartline and ticks are an overlay, not selectable geometry. Other ride versions are read-only.

For an editable ride with transitions, choose an interval under **Transition Target** by lane and ride ticks (100 ticks per second, independent of Blender frames). For First Drop’s pullout, choose **Pitch · Ride ticks 325–650**. Click **Edit Target**, enter the new normal load in g, then click **Save Target** to save and re-solve. **Cancel** leaves the file untouched. Blender Undo and Redo step through target edits and anchor moves in order; an intervening external save prevents replay over that revision.

The panel reports where the solve ended. A stalled or unsatisfiable ride shows only its solved prefix. External saves refresh the anchor and overlay. Use KexEdit to write while Blender is editing: the add-on checks the file again just before replacement, but a writer that ignores KexEdit’s lock can still race with that replacement. **Clear** stops following the file and removes both. The overlay isn't stored in the blend file.

## Build and check from the repository root

With Cargo, Python 3, `zip`, `unzip` and Blender 5.3 installed, run:

```sh
rustup component add rust-docs rust-src
dir=$(mktemp -d)
sh blender/build.sh "$dir/kexedit_path.zip"
unzip -q "$dir/kexedit_path.zip" -d "$dir/kexedit_path"
python3 blender/check.py --pose "$dir/kexedit_path"
python3 blender/check.py "$dir/kexedit_path"
BLENDER_USER_RESOURCES="$dir/user" blender -b --factory-startup --python-exit-code 1 -P blender/check.py -- "$dir/kexedit_path.zip"
```

Background Blender checks file updates, operators and worker shutdown, not drawing. To check the viewport, keep `dir` from the build above and use an isolated display. The check installs the zip and writes a disposable First Drop ride and screenshots into a fresh directory.

```sh
(
    set -eu
    test -f "${dir:?Build the extension first}/kexedit_path.zip"
    cargo build --locked --release --manifest-path src/authoring/rust/Cargo.toml \
        --features cli --bin kexedit --target-dir "$dir/target"
    view=$(mktemp -d)
    printf 'Viewport evidence: %s\n' "$view"
    BLENDER_USER_RESOURCES="$view/user" blender --factory-startup --enable-event-simulate \
        --python-exit-code 1 -P blender/check-viewport.py -- \
        "$dir/kexedit_path.zip" "$dir/target/release/kexedit" "$view"
    test -f "$view/passed"
)
```

## Native reader development (Linux x64)

To check the reader independently of Blender, run from the repository root:

```sh
dir=$(mktemp -d)
manifest=src/authoring/rust/Cargo.toml
cargo test --locked --manifest-path "$manifest" --target-dir "$dir" --features ffi --lib ffi::tests
python3 -B blender/check-native.py
cargo rustc --locked --release --manifest-path "$manifest" --target-dir "$dir" --features ffi --lib --crate-type cdylib
python3 -B blender/check-native.py "$dir/release/libkexedit_authoring.so"
# Negative control: must fail the straight chord's first endpoint assertion.
python3 -B blender/check-native.py --wrong-axis "$dir/release/libkexedit_authoring.so"
```

`native.RideReader.read` solves synchronously, so call it in the worker, not on Blender’s UI thread. Its line pairs are already in Blender axes.
