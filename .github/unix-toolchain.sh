#!/usr/bin/env bash
set -euo pipefail
cd "$RUNNER_TEMP"
case "$(uname -s):$(uname -m)" in
    Linux:x86_64)
        checksum=(sha256sum)
        blood=linux-x86_64
        blood_sha=6722f48ec0407017595c0539682077132385607710f1657e3766884a6483365b
        llvm=LLVM-22.1.8-Linux-X64
        llvm_sha=df0e1ecf16caf3489a272a5eea4eec9b0d82878f6477fa309504f918a0006384 ;;
    Darwin:arm64)
        checksum=(shasum -a 256)
        blood=macos-arm64
        blood_sha=67037f4b13d6e8eacfd9f320dac2a02f9f6fe393263bed06d02ba281db2d9ee1
        llvm=LLVM-22.1.8-macOS-ARM64
        llvm_sha=f260f4f7c0d430828a81ae8a3826a1d63fc0963ec2459489308cc23b1f7eab4f
        sdk=$(xcrun --show-sdk-path)
        echo "SDKROOT=$sdk" >> "$GITHUB_ENV" ;;
    *) echo 'Expected Linux x64 or macOS arm64' >&2; exit 1 ;;
esac
fetch() {
    curl --fail --location --retry 3 --output "$2" "https://github.com/$1/$2"
    echo "$3  $2" | "${checksum[@]}" -c -
}
archive=blood-0.0.28-$blood.tar.gz
fetch anomalyco/blood/releases/download/v0.0.28 "$archive" "$blood_sha"
mkdir blood
tar -xf "$archive" -C blood
fetch llvm/llvm-project/releases/download/llvmorg-22.1.8 "$llvm.tar.xz" "$llvm_sha"
tar -xf "$llvm.tar.xz" "$llvm/bin" "$llvm/lib/clang"
bin=$PWD/$llvm/bin
"$PWD/blood/blood" --version
"$bin/clang" --version | grep 'clang version 22\.1\.8'
"$bin/wasm-ld" --version | grep 'LLD 22\.1\.8'
printf '%s\n' "$PWD/blood" "$bin" >> "$GITHUB_PATH"
printf '%s\n' "BLOOD_CC=$bin/clang" "BLOOD_WASM_LD=$bin/wasm-ld" BLOOD_TEST_CC=clang >> "$GITHUB_ENV"
