# Run in the same PowerShell step as the build to retain the MSVC environment.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$zip = Join-Path $env:RUNNER_TEMP blood.zip
Invoke-WebRequest 'https://github.com/anomalyco/blood/releases/download/v0.0.28/blood-0.0.28-windows-x86_64.zip' -OutFile $zip
if ((Get-FileHash $zip).Hash -ne '096ab95093b94792736121437f43f5eed7a240d14030196c126db79dd1f6aa0b') {
    throw 'Blood archive checksum mismatch'
}
$root = Join-Path $env:RUNNER_TEMP blood
Expand-Archive $zip -DestinationPath $root
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
& "$vs\Common7\Tools\Launch-VsDevShell.ps1" -Arch amd64 -HostArch amd64 -SkipAutomaticLocation
$llvm = 'clang+llvm-22.1.8-x86_64-pc-windows-msvc'
$archive = Join-Path $env:RUNNER_TEMP llvm.tar.xz
$asset = [Uri]::EscapeDataString("$llvm.tar.xz")
Invoke-WebRequest "https://github.com/llvm/llvm-project/releases/download/llvmorg-22.1.8/$asset" -OutFile $archive
if ((Get-FileHash $archive).Hash -ne 'd96c2cc1736f4eb7fa43cb9bbdf56d93551a9ae0a9aadb9c99c3c3b2b712a234') {
    throw 'LLVM archive checksum mismatch'
}
tar.exe -xf $archive -C $env:RUNNER_TEMP "$llvm/bin" "$llvm/lib/clang"
$bin = Join-Path $env:RUNNER_TEMP "$llvm\bin"
$env:PATH = "$root\bin;$bin;$env:ProgramFiles\Git\bin;$env:PATH"
$env:BLOOD_CC = "$bin\clang.exe"
$env:BLOOD_WASM_LD = "$bin\wasm-ld.exe"
Get-Command cl.exe, llvm-readobj.exe
& $env:BLOOD_CC --version
& $env:BLOOD_WASM_LD --version
& "$bin\lld-link.exe" --version
blood --version
