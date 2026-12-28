#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 || $1 == --help ]]; then
    echo 'Usage: bash scripts/package-runtime.sh NEW_OUTPUT_DIR'
    echo 'Local rehearsal only: the embedded Bun runtime is not cleared for publication.'
    echo 'Prerequisites (in the checkout): bun install --frozen-lockfile; rustup target add x86_64-unknown-linux-musl; rustup component add rust-docs'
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

target=x86_64-unknown-linux-musl
rust_docs=$(rustc --print sysroot)/share/doc/rust
if [[ ! -f $rust_docs/COPYRIGHT-library.html ]]; then
    echo 'Missing Rust library notices. Run rustup component add rust-docs for the active toolchain.' >&2
    exit 1
fi
cargo build --locked --release --manifest-path src/authoring/rust/Cargo.toml \
    --features motion --bin kexedit-solve --target "$target" --target-dir "$target_dir"
mkdir -- "$work/bin"
install -m 755 -- "$target_dir/$target/release/kexedit-solve" "$work/bin/"
bun build --compile --target=bun-linux-x64-baseline \
    --no-compile-autoload-dotenv --no-compile-autoload-bunfig \
    --no-compile-autoload-package-json --no-compile-autoload-tsconfig \
    --metafile="$work/blitz.json" --outfile "$work/bin/kexedit-blitz" src/track/kexedit-blitz.ts

notices=THIRD_PARTY_NOTICES.txt
python3 -B scripts/generate-runtime-notices.py "$work/blitz.json" "$target" "$rust_docs" > "$work/bin/$notices"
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
