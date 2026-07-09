# Install Sema on Windows: build the runtime and place `sema.exe` on PATH.
# Requires Rust (https://rustup.rs). Usage:
#   powershell -ExecutionPolicy Bypass -File scripts/install.ps1 [-Features "real-model"]
param(
  [string]$Features = "",
  [string]$Prefix = "$env:USERPROFILE\.sema\bin"
)
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
  Write-Error "Rust/cargo required: https://rustup.rs"; exit 1
}

$featArgs = @()
if ($Features -ne "") { $featArgs = @("--features", $Features) }

Write-Host "== building sema (release) =="
cargo build --release -p sema-cli @featArgs

New-Item -ItemType Directory -Force -Path $Prefix | Out-Null
Copy-Item -Force target\release\sema.exe (Join-Path $Prefix "sema.exe")
Write-Host "installed: $Prefix\sema.exe"
Write-Host "note: add $Prefix to your PATH (System > Environment Variables)."
Write-Host "done. try:  sema run examples\graphrag"
