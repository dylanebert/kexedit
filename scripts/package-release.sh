#!/usr/bin/env bash
set -euo pipefail

# The Path check uses the same build without requiring the runtime toolchain.
if [[ $# -lt 1 || $# -gt 2 || ( $# == 2 && $2 != --runtime ) ]]; then
    echo 'Usage: bash scripts/package-release.sh NEW_OUTPUT_DIR [--runtime]' >&2
    exit 1
fi

# Use a new directory so unrelated files cannot become release assets.
output=$1
mkdir -- "$output"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

sh blender/build.sh "$work/kexedit_path.zip"
diff -u <(printf '%s\n' THIRD_PARTY_NOTICES.txt __init__.py anchor.py blender_manifest.toml file_edit.py kexedit libkexedit_authoring.so live.py native.py pose.py worker.py | LC_ALL=C sort) \
    <(unzip -Z1 "$work/kexedit_path.zip" | LC_ALL=C sort)
unzip -q "$work/kexedit_path.zip" -d "$work/kexedit_path"
python3 -B - "$work/kexedit_path/blender_manifest.toml" <<'PY'
import sys

try:
    import tomllib
except ImportError:
    sys.exit('Blender package checks require Python 3.11 or newer (tomllib)')

try:
    with open(sys.argv[1], 'rb') as file:
        manifest = tomllib.load(file)
except (OSError, ValueError) as error:
    sys.exit(f'Invalid blender_manifest.toml: {error}')

for key, expected in {'id': 'kexedit_path', 'type': 'add-on', 'blender_version_min': '5.3.0',
                      'platforms': ['linux-x64']}.items():
    if manifest.get(key) != expected:
        sys.exit(f'Invalid blender_manifest.toml: {key} must be {expected!r}')
PY
python3 -B blender/check-native.py
python3 -B blender/check-native.py "$work/kexedit_path/libkexedit_authoring.so"
python3 -B blender/check.py --pose "$work/kexedit_path"
python3 -B blender/check.py "$work/kexedit_path"
mv -- "$work/kexedit_path.zip" "$output/"
assets=(kexedit_path.zip)
if [[ ${2:-} == --runtime ]]; then
    bash scripts/package-runtime.sh "$work/runtime"
    runtime=kexedit-runtime-linux-x64.tar.gz
    mv -- "$work/runtime/$runtime" "$output/"
    assets+=("$runtime")
fi
(
    cd "$output"
    sha256sum "${assets[@]}" > SHA256SUMS
    sha256sum -c SHA256SUMS
    diff -u <(printf '%s\n' "${assets[@]}" SHA256SUMS | LC_ALL=C sort) <(ls -1A | LC_ALL=C sort)
)
