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
$env:PATH = "$root\bin;$env:ProgramFiles\LLVM\bin;$env:ProgramFiles\Git\bin;$env:PATH"
Get-Command cl.exe, lld-link.exe, llvm-readobj.exe, wasm-ld.exe
clang --version
blood --version
