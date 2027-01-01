#!/usr/bin/env bash
set -euo pipefail
CDPATH= cd "$(dirname "$0")/.."
mkdir -p pkg/viewer/target
exec blood build viewer --target wasm32-unknown-unknown --emit cdylib --release -o pkg/viewer/target/kexedit_view.wasm
