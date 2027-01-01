#!/usr/bin/env bash
set -euo pipefail
CDPATH= cd "$(dirname "$0")/../src"
mkdir -p authoring/viewer/target
exec blood build viewer --target wasm32-unknown-unknown --emit cdylib --release -o authoring/viewer/target/kexedit_view.wasm
