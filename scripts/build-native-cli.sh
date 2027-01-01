#!/usr/bin/env bash
set -euo pipefail
CDPATH= cd "$(dirname "${BASH_SOURCE[0]}")/.."
mkdir -p .artifacts/blood
if [[ ${OS:-} == Windows_NT ]]; then exec python -B scripts/windows_blood.py >&2; fi
cd src
exec blood build kexedit.main --release -o ../.artifacts/blood/kexedit >&2
