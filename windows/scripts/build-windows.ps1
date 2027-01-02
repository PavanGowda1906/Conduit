# Builds Conduit for Windows on a Windows PC: Rust bridge (via cargokit) + Flutter release build with
# the scrcpy bundle, then optionally a portable zip and an Inno Setup installer. CI runs the same
# script (.github/workflows/ci.yml and release.yml).
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 [-Version 2026.12.6] [-Installer] [-Zip] [-SkipTests]
# Expects this folder inside the Conduit repo (the shared Rust crates in ..\crates).
param(
  [string]$Version = '',
  [switch]$Installer,
  [switch]$Zip,
  [switch]$SkipTests,
  # A .pfx to sign with; its password is in CONDUIT_SIGN_PASSWORD. Without it nothing is signed.
  [string]$Certificate = ''
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Need($cmd, $hint) {
  if (-not (Get-Command $cmd -ErrorAction SilentlyContinue)) { throw "$cmd not found: $hint" }
}
# Signs our own programs. The password goes to signtool, which is the only way it takes one.
function Sign([string[]]$files) {
  if (-not $Certificate) { return }
  $tool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" | Sort-Object FullName | Select-Object -Last 1
  if (-not $tool) { throw 'signtool was not found (Windows SDK)' }
  & $tool.FullName sign /q /f $Certificate /p $env:CONDUIT_SIGN_PASSWORD /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 @files
  Check 'signing'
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

flutter build windows --release --build-name $Version --build-number 1 "--dart-define=CONDUIT_VERSION=$Version"; Check 'flutter build windows'
$release = Join-Path $root 'build\windows\x64\runner\Release'
foreach ($f in @('conduit_windows.exe', 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll', 'scrcpy\scrcpy.exe', 'scrcpy\adb.exe')) {
  if (-not (Test-Path (Join-Path $release $f))) { throw "The build has no $f" }
}
if (-not (Get-ChildItem $release -Filter 'rust_lib_conduit_windows*.dll')) { throw 'The build has no Rust library' }

# The command-line tool, next to the app: it uses the same adb and scrcpy.
$env:CONDUIT_VERSION = $Version
cargo build --release --locked --manifest-path rust\Cargo.toml -p conduit_cli; Check 'conduit-cli build'
Copy-Item rust\target\release\conduit-cli.exe $release
if ((& (Join-Path $release 'conduit-cli.exe') --version) -ne "conduit-cli $Version") { throw 'conduit-cli has another version' }

Sign (@('conduit_windows.exe', 'conduit-cli.exe') + @(Get-ChildItem $release -Filter 'rust_lib_conduit_windows*.dll').Name | ForEach-Object { Join-Path $release $_ })

# Our license, and the licenses of the Rust libraries (Flutter's are in the app, scrcpy's next to it).
Copy-Item (Join-Path $root '..\LICENSE') (Join-Path $release 'LICENSE.txt')
& (Join-Path $PSScriptRoot 'rust-licenses.ps1') -Destination (Join-Path $release 'THIRD-PARTY-RUST.txt')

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
  Sign @("$dist\Conduit-Setup-$Version.exe")
  Write-Host "Installer: $dist\Conduit-Setup-$Version.exe"
}

# What this run made, for whoever downloads it.
$made = @(Get-ChildItem $dist -File | Where-Object { $_.Name -in @("Conduit-Windows-$Version-x64.zip", "Conduit-Setup-$Version.exe") })
if ($made) {
  $made | ForEach-Object { '{0}  {1}' -f (Get-FileHash -Algorithm SHA256 $_.FullName).Hash.ToLowerInvariant(), $_.Name } |
    Set-Content -Encoding Ascii (Join-Path $dist 'SHA256SUMS.txt')
}
Write-Host "App: $release\conduit_windows.exe"
