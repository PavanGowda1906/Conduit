# Builds Conduit for Windows on a Windows PC: Rust bridge (via cargokit) + Flutter release build with
# the scrcpy bundle, then optionally a portable zip and an Inno Setup installer. CI runs the same
# script (.github/workflows/ci.yml and release.yml).
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 [-Version 2026.12.6] [-Installer] [-Zip] [-SkipTests]
# Expects this folder inside the Conduit repo (the shared Rust crates in ..\crates).
param(
  [string]$Version = '',
  [switch]$Installer,
  [switch]$Zip,
  [switch]$SkipTests
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Need($cmd, $hint) {
  if (-not (Get-Command $cmd -ErrorAction SilentlyContinue)) { throw "$cmd not found: $hint" }
}
function Check($what) { if ($LASTEXITCODE) { throw "$what failed (exit $LASTEXITCODE)" } }

Need flutter 'install Flutter and add it to PATH'
Need cargo 'install Rust from https://rustup.rs (MSVC toolchain)'
if (-not (Test-Path (Join-Path $root '..\crates\conduit-ffi'))) {
  throw 'The shared Rust crates (..\crates) were not found: build from a full checkout of the Conduit repo'
}

if (-not $Version) {
  $Version = (Select-String -Path pubspec.yaml -Pattern '^version:\s*([0-9.]+)').Matches[0].Groups[1].Value
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Version must be MAJOR.MINOR.PATCH, got '$Version'" }

flutter pub get; Check 'flutter pub get'
if (-not $SkipTests) {
  Push-Location rust; cargo test --workspace --locked; $code = $LASTEXITCODE; Pop-Location
  if ($code) { throw 'cargo test failed' }
  flutter test test; Check 'flutter test'
}

# scrcpy first: the CMake install step copies windows\scrcpy next to the exe as scrcpy\.
& (Join-Path $PSScriptRoot 'fetch-scrcpy-windows.ps1')

flutter build windows --release --build-name $Version --build-number 1; Check 'flutter build windows'
$release = Join-Path $root 'build\windows\x64\runner\Release'
foreach ($f in @('conduit_windows.exe', 'scrcpy\scrcpy.exe', 'scrcpy\adb.exe')) {
  if (-not (Test-Path (Join-Path $release $f))) { throw "The build has no $f" }
}
if (-not (Get-ChildItem $release -Filter 'rust_lib_conduit_windows*.dll')) { throw 'The build has no Rust library' }

$dist = Join-Path $root 'build\dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null

if ($Zip) {
  $zipPath = Join-Path $dist "Conduit-Windows-$Version-x64.zip"
  if (Test-Path $zipPath) { Remove-Item $zipPath }
  Compress-Archive -Path (Join-Path $release '*') -DestinationPath $zipPath
  Write-Host "Portable zip: $zipPath"
}

if ($Installer) {
  $iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
  if (-not $iscc) { $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" }
  if (-not (Test-Path $iscc)) { throw 'Inno Setup 6 not found (winget install JRSoftware.InnoSetup)' }
  & $iscc "/DAppVersion=$Version" "/DSourceDir=$release" "/DOutputDir=$dist" windows\installer\conduit.iss
  Check 'installer build'
  Write-Host "Installer: $dist\Conduit-Setup-$Version.exe"
}
Write-Host "App: $release\conduit_windows.exe"
