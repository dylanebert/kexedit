#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 || $1 == --help ]]; then
    echo 'Usage: bash scripts/package-runtime.sh NEW_OUTPUT_DIR'
    echo 'Requires the official Node.js v26.13.1 Linux x64 distribution on PATH.'
    echo 'In the checkout: bun install --frozen-lockfile; rustup target add x86_64-unknown-linux-musl; rustup component add rust-docs rust-src'
    [[ ${1:-} == --help ]]
    exit
fi

if [[ $(uname -s) != Linux || $(uname -m) != x86_64 ]]; then
    echo 'The runtime package must be built on Linux x64.' >&2
    exit 1
fi

# Pass a new output directory. Build from the repository, not the caller's directory.
output=$(realpath -m -- "$1")
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
target_dir=$(realpath -m -- "${CARGO_TARGET_DIR:-$root/src/authoring/rust/target}")
work=$(mktemp -d /tmp/kexedit-runtime.XXXXXX)
trap 'rm -rf -- "$work"' EXIT
cd "$root"

# Audit the actual Node executable and notices, not just the version string.
node=$(realpath -- "$(command -v node)")
node_license=$(dirname -- "$node")/../LICENSE
if ! (cd -- "$(dirname -- "$node")" && sha256sum --check --status <<'EOF'
d931c649850ffa7155b8ceffb400dc916ef325866e509cc52ae36e33e8fbb9a9  node
8e603aa87c70d36e497004f0dec63111511cb61b7d65ace12e10ea791599286c  ../LICENSE
EOF
); then
    echo 'Node binary or LICENSE did not match the audited official v26.13.1 Linux x64 distribution.' >&2
    exit 1
fi

target=x86_64-unknown-linux-musl
cargo build --locked --release --manifest-path src/authoring/rust/Cargo.toml \
    --features motion --bin kexedit-solve --target "$target" --target-dir "$target_dir"
mkdir -- "$work/bin"
install -m 755 -- "$target_dir/$target/release/kexedit-solve" "$work/bin/"
bun build --target=node --format=cjs --metafile="$work/blitz.json" \
    --outfile "$work/blitz.cjs" src/track/kexedit-blitz.ts
(
    cd "$work"
    printf '%s\n' '{"main":"blitz.cjs","mainFormat":"commonjs","output":"bin/kexedit-blitz","disableExperimentalSEAWarning":true,"execArgvExtension":"none"}' > sea.json
    env -u NODE_OPTIONS "$node" --build-sea sea.json
)

notices=THIRD_PARTY_NOTICES.txt
python3 -B scripts/generate-runtime-notices.py runtime "$target" "${RUSTC:-rustc}" \
    "$work/blitz.json" "$node_license" > "$work/bin/$notices"
archive=kexedit-runtime-linux-x64.tar.gz
files=(kexedit-solve kexedit-blitz "$notices")
tar -czf "$work/$archive" -C "$work/bin" "${files[@]}"
(
    cd "$work"
    sha256sum "$archive" > SHA256SUMS
    sha256sum -c SHA256SUMS
    diff -u <(printf '%s\n' "${files[@]}") <(tar -tzf "$archive")
    mkdir -- extracted
    tar -xzf "$archive" -C extracted
    cd extracted
    cmp -- "../bin/$notices" "$notices"
    test ! -x "$notices"
    python3 -I -B "$root/scripts/smoke-runtime.py" "$root/src/track/paint-arc.kex"
)
mkdir -- "$output"
mv -- "$work/$archive" "$work/SHA256SUMS" "$output/"
printf '%s\n' "$output/$archive"
