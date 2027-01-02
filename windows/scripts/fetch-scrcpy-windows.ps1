<#
.SYNOPSIS
  Downloads the official scrcpy Windows release Conduit bundles for Mirror & Camera, verifies its
  SHA-256 against the release's published SHA256SUMS.txt and a hash pinned
  below, and extracts it to windows\scrcpy\. The CMake install step then copies that folder next to
  conduit_windows.exe as scrcpy\ (scrcpy.exe, scrcpy-server, SDL3/FFmpeg DLLs, adb.exe).

  Network use: HTTPS to github.com (and its release-asset CDN) only, at build time. The app itself
  never downloads anything.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\fetch-scrcpy-windows.ps1
#>
param(
  # v5.0.1: the same client/server version the macOS app builds (patched) in scripts/build-scrcpy.sh.
  [string]$Version = 'v5.0.1',
  [ValidateSet('win64', 'win32', 'winarm64')]
  [string]$Arch = 'win64',
  [string]$Destination = (Join-Path (Split-Path -Parent $PSScriptRoot) 'windows\scrcpy')
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'  # the progress bar makes Invoke-WebRequest very slow on 5.1
Set-StrictMode -Version Latest
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

# Hashes published in https://github.com/Genymobile/scrcpy/releases/download/v5.0.1/SHA256SUMS.txt
# (checked 2026-12-06). A mismatch with the downloaded SHA256SUMS.txt aborts too.
$Pinned = @{
  'v5.0.1/win64'    = 'b12a2c4ee8be317422451fc7dcf8ee20a71b5ea7ef9ad73ddd825a25316227a5'
  'v5.0.1/win32'    = '0cb65ebf1bce892fa4d1502d699af0c7a1a7f24d7febcb9ef72894e3f23fc2ad'
  'v5.0.1/winarm64' = '16c3fc2068df64946f670e3504b4752073ebae47a416a45b46e79a5ab19c689b'
}

if ($Version -notmatch '^v\d+\.\d+(\.\d+)?$') { throw "Unexpected version '$Version'" }
$base = "https://github.com/Genymobile/scrcpy/releases/download/$Version"
$zipName = "scrcpy-$Arch-$Version.zip"

function Get-Https([string]$Uri, [string]$OutFile) {
  if (([Uri]$Uri).Scheme -ne 'https') { throw "Refusing non-HTTPS URL: $Uri" }
  Write-Host "Downloading $Uri"
  Invoke-WebRequest -Uri $Uri -OutFile $OutFile -UseBasicParsing -MaximumRedirection 5
}

$work = Join-Path ([IO.Path]::GetTempPath()) ("conduit-scrcpy-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
try {
  $sums = Join-Path $work 'SHA256SUMS.txt'
  $zip = Join-Path $work $zipName
  Get-Https "$base/SHA256SUMS.txt" $sums
  Get-Https "$base/$zipName" $zip

  $published = $null
  foreach ($line in Get-Content $sums) {
    if ($line -match '^([0-9a-fA-F]{64})\s+\*?(\S+)\s*$' -and $Matches[2] -eq $zipName) { $published = $Matches[1].ToLowerInvariant() }
  }
  if (-not $published) { throw "$zipName is not listed in SHA256SUMS.txt" }
  $key = "$Version/$Arch"
  if (-not $Pinned.ContainsKey($key)) { throw "No pinned hash for $key. Check the release, then add its hash to this script." }
  if ($Pinned[$key] -ne $published) {
    throw "SHA256SUMS.txt disagrees with the pinned hash for $key"
  }
  $actual = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash.ToLowerInvariant()
  if ($actual -ne $published) { throw "SHA-256 mismatch for ${zipName}: expected $published, got $actual" }
  Write-Host "SHA-256 verified: $actual"

  $unpacked = Join-Path $work 'x'
  Expand-Archive -Path $zip -DestinationPath $unpacked
  $src = Join-Path $unpacked "scrcpy-$Arch-$Version"
  foreach ($f in @('scrcpy.exe', 'scrcpy-server', 'SDL3.dll')) {
    if (-not (Test-Path (Join-Path $src $f))) { throw "The archive has no $f" }
  }
  if (Test-Path $Destination) { Remove-Item -Recurse -Force $Destination }
  New-Item -ItemType Directory -Path $Destination | Out-Null
  # The terminal helpers are not needed next to Conduit.
  Get-ChildItem $src | Where-Object { $_.Name -notin @('open_a_terminal_here.bat', 'scrcpy-noconsole.vbs') } |
    Copy-Item -Destination $Destination -Recurse
  Set-Content -Path (Join-Path $Destination 'VERSION.txt') -Value "scrcpy $Version $Arch sha256=$actual"
  Write-Host "scrcpy $Version ($Arch) ready in $Destination"
}
finally {
  Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
