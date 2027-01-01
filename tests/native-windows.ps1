$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
bash scripts/build-native-cli.sh
$binary = (Resolve-Path .artifacts/blood/kexedit.exe).Path
bun --no-install tests/cli-contract.ts native --files -- $binary
bun test ./tests/native-documents.check.ts
$env:CARGO_BIN_EXE_kexedit = $binary
rustc --edition=2021 --test --cfg 'feature="cli"' src/authoring/rust/tests/windows_file.rs -o .artifacts/windows-file.exe
$result = ./.artifacts/windows-file.exe
$result
if (!($result -match '^test result: ok\. 2 passed; 0 failed; 0 ignored;')) { throw 'Missing Windows file tests' }
