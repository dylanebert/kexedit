#!/usr/bin/env bash
set -euo pipefail
archive=$(realpath -e -- "$1")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
# Exercise the Xvfb window even when launched from a Wayland session.
unset WAYLAND_DISPLAY WAYLAND_SOCKET
export LIBGL_ALWAYS_SOFTWARE=1

BLENDER_USER_RESOURCES="$work/background" xvfb-run -a "$BLENDER" -b --factory-startup --gpu-backend opengl \
    --python-exit-code 1 -P blender/check.py -- "$archive"

unzip -p "$archive" kexedit > "$work/kexedit"
chmod +x "$work/kexedit"
KEXEDIT_XVFB_CAPTURE=1 BLENDER_USER_RESOURCES="$work/viewport" \
    xvfb-run -a -s '-screen 0 1280x1024x24' "$BLENDER" --factory-startup --gpu-backend opengl \
    --enable-event-simulate --python-exit-code 1 -P blender/check-viewport.py -- \
    "$archive" "$work/kexedit" "$work"
test -f "$work/passed"
