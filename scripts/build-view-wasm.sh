#!/usr/bin/env bash
set -euo pipefail
CDPATH= cd "$(dirname "$0")/.."
mkdir -p src/authoring/viewer/target
exec blood build viewer --target wasm32-unknown-unknown --emit cdylib --release -o src/authoring/viewer/target/kexedit_view.wasm
