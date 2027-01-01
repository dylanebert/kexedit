#!/usr/bin/env bash
set -euo pipefail
CDPATH= cd "$(dirname "${BASH_SOURCE[0]}")/.."
if [[ ${KEXEDIT_CORE:-rust} == blood ]]; then
    mkdir -p .artifacts/blood
    cd src
    exec blood build kexedit.main --release -o ../.artifacts/blood/kexedit >&2
fi
manifest=src/authoring/rust/Cargo.toml
cargo build --locked --manifest-path "$manifest" --target-dir src/authoring/rust/target \
    --release --features cli --bin kexedit "$@"
