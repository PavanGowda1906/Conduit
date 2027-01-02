# Builds and starts Conduit for development.
#   powershell -ExecutionPolicy Bypass -File scripts\run-windows.ps1 [-Fake [-Scenario demo]] [-Release]
# -Fake uses made-up data: no Rust library, no phone.
param([switch]$Fake, [string]$Scenario = 'demo', [switch]$Release)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
if ($Scenario -notmatch '^[A-Za-z0-9_-]+$') { throw 'That is not a scenario name' }
$arguments = @('run', '-d', 'windows')
if ($Release) { $arguments += '--release' }
if ($Fake) { $arguments += "--dart-define=CONDUIT_FAKE=$Scenario" }
elseif (-not (Test-Path 'windows\scrcpy\scrcpy.exe')) { & (Join-Path $PSScriptRoot 'fetch-scrcpy-windows.ps1') }
flutter @arguments
exit $LASTEXITCODE
