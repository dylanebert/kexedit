#!/bin/sh
set -eu
output=$(realpath -m "${1:-/tmp/kexedit_path.zip}")
cd "$(dirname "$0")/.."
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
[ "$(uname -s):$(uname -m)" = Linux:x86_64 ] || { echo 'Linux x64 required' >&2; exit 1; }
(
    cd src
    export BLOOD_CPU=generic
    blood build native --emit cdylib --release -o "$stage/libkexedit_authoring.so"
    blood build kexedit.main --release -o "$stage/kexedit"
)
python3 -B scripts/generate-runtime-notices.py path x86_64-unknown-linux-gnu > "$stage/THIRD_PARTY_NOTICES.txt"
zip -j "$stage/kexedit_path.zip" blender/extension/__init__.py blender/extension/live.py blender/extension/worker.py \
    blender/extension/pose.py blender/extension/anchor.py blender/extension/file_edit.py blender/extension/blender_manifest.toml \
    blender/native.py "$stage/libkexedit_authoring.so" "$stage/kexedit" "$stage/THIRD_PARTY_NOTICES.txt"
mv "$stage/kexedit_path.zip" "$output"
