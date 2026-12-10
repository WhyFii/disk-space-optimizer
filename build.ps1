# Builds Disk Space Optimizer with the Rust GNU toolchain + WinLibs MinGW.
# Usage:  .\build.ps1          (release build)
#         .\build.ps1 -Run     (build and start the app)
param([switch]$Run)

$ErrorActionPreference = "Stop"
$mingw = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Directory -Filter "BrechtSanders.WinLibs*" -ErrorAction SilentlyContinue |
    ForEach-Object { Join-Path $_.FullName "mingw64\bin" } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $mingw) { throw "MinGW not found. Install it with: winget install BrechtSanders.WinLibs.POSIX.UCRT" }

$env:Path = "$mingw;$env:USERPROFILE\.cargo\bin;$env:Path"
Set-Location $PSScriptRoot
# cargo prints progress on stderr; don't treat that as a failure.
$ErrorActionPreference = "Continue"
cargo build --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "Built: $PSScriptRoot\target\release\disk-space-optimizer.exe"
if ($Run) { Start-Process "$PSScriptRoot\target\release\disk-space-optimizer.exe" }
