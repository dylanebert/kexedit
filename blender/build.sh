#!/bin/sh
set -eu
output=$(realpath -m "${1:-/tmp/kexedit_path.zip}")
if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    CARGO_TARGET_DIR=$(realpath -m "$CARGO_TARGET_DIR")
fi
cd "$(dirname "$0")/.."
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
[ "$(uname -s):$(uname -m)" = Linux:x86_64 ] || { echo 'Linux x64 required' >&2; exit 1; }
target=${CARGO_TARGET_DIR:-src/authoring/rust/target}
rustc=${RUSTC:-rustc}
if [ "${KEXEDIT_CORE:-rust}" = blood ]; then
    host=x86_64-unknown-linux-gnu
    target=$stage
    mkdir "$target/release"
    (
        cd src
        export BLOOD_CPU=generic
        blood build native --emit cdylib --release --offline -o "$target/release/libkexedit_authoring.so"
        blood build kexedit.main --release --offline -o "$target/release/kexedit"
    )
else
    manifest=src/authoring/rust/Cargo.toml
    cargo rustc --locked --release --manifest-path "$manifest" \
        --target-dir "$target" --features ffi --lib --crate-type cdylib
    cargo build --locked --release --manifest-path "$manifest" --target-dir "$target" --features cli --bin kexedit
    host=$("$rustc" --print host-tuple)
fi
python3 -B scripts/generate-runtime-notices.py path "$host" "$rustc" > "$stage/THIRD_PARTY_NOTICES.txt"
zip -j "$stage/kexedit_path.zip" blender/extension/__init__.py blender/extension/live.py blender/extension/worker.py \
    blender/extension/pose.py blender/extension/anchor.py blender/extension/file_edit.py blender/extension/blender_manifest.toml \
    blender/native.py "$target/release/libkexedit_authoring.so" "$target/release/kexedit" "$stage/THIRD_PARTY_NOTICES.txt"
mv "$stage/kexedit_path.zip" "$output"
