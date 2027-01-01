$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
bash scripts/build-native-cli.sh
$binary = (Resolve-Path .artifacts/blood/kexedit.exe).Path
bun --no-install tests/cli-contract.ts native --files -- $binary
bun test ./tests/native-documents.check.ts
python -B tests/file-edit.py $binary
