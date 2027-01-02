# Every check a change has to pass on Windows, with a summary. No phone is used.
#   powershell -ExecutionPolicy Bypass -File scripts\test-windows.ps1 [-Core]
# -Core also tests the shared crates (..\crates), for changes there.
param([switch]$Core)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)

$steps = [ordered]@{
  'serial rules'      = { powershell -NoProfile -ExecutionPolicy Bypass -File scripts\phone-serial.ps1 -SelfTest }
  'rust workspace'    = { cargo test --manifest-path rust\Cargo.toml --workspace --locked }
  'host, MSVC target' = { cargo check --manifest-path rust\host\Cargo.toml --target x86_64-pc-windows-msvc --locked }
  'flutter analyze'   = { flutter analyze }
  'flutter test'      = { flutter test }
}
if ($Core) { $steps['shared crates'] = { cargo test --manifest-path ..\Cargo.toml --workspace --locked } }

$results = foreach ($name in $steps.Keys) {
  Write-Host "== $name"
  $began = Get-Date
  & $steps[$name] | Out-Host
  [pscustomobject]@{ Check = $name; Result = $(if ($LASTEXITCODE) { 'FAILED' } else { 'passed' }); Seconds = [int]((Get-Date) - $began).TotalSeconds }
}
$results | Format-Table -AutoSize | Out-Host
if ($results.Result -contains 'FAILED') { exit 1 }
