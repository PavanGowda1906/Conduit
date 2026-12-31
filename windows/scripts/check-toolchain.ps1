<#
.SYNOPSIS
  Checks that this PC can build Conduit for Windows. Read-only: no network, installs nothing.
  Prints PASS / WARN / FAIL per tool and exits 1 when anything FAILs. -Json prints the same as JSON.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File windows\scripts\check-toolchain.ps1 [-Json]
#>
param([switch]$Json)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$windowsDir = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent $windowsDir
$checks = New-Object System.Collections.ArrayList

function Add-Check([string]$Name, [string]$Status, [string]$Detail) {
  [void]$checks.Add([pscustomobject]@{ name = $Name; status = $Status; detail = $Detail })
}

function Find-Tool([string]$Name, [string[]]$Fallbacks = @()) {
  $cmd = Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($cmd) { return $cmd.Source }
  foreach ($f in $Fallbacks) { if (Test-Path -LiteralPath $f -PathType Leaf) { return $f } }
  return $null
}

# First output line of a native tool, or $null when it fails.
function Get-FirstLine([string]$Exe, [string[]]$Arguments) {
  $old = $ErrorActionPreference
  $ErrorActionPreference = 'Continue'
  try {
    $out = @(& $Exe @Arguments 2>$null)
    if ($LASTEXITCODE -or -not $out.Count) { return $null }
    return "$($out[0])".Trim()
  } catch { return $null } finally { $ErrorActionPreference = $old }
}

function Get-Pin([string]$File, [string]$Pattern) {
  $m = Select-String -LiteralPath $File -Pattern $Pattern | Select-Object -First 1
  if ($m) { return $m.Matches[0].Groups[1].Value }
  return $null
}

# git
$git = Find-Tool 'git.exe'
if ($git) { Add-Check 'git' 'PASS' (Get-FirstLine $git @('--version')) } else { Add-Check 'git' 'FAIL' 'winget install Git.Git' }

# Rust
$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
foreach ($tool in 'cargo', 'rustc') {
  $exe = Find-Tool "$tool.exe" @((Join-Path $cargoBin "$tool.exe"))
  $version = if ($exe) { Get-FirstLine $exe @('--version') } else { $null }
  if ($version) { Add-Check $tool 'PASS' $version } else { Add-Check $tool 'FAIL' 'winget install Rustlang.Rustup' }
}
$rustup = Find-Tool 'rustup.exe' @((Join-Path $cargoBin 'rustup.exe'))
$target = 'x86_64-pc-windows-msvc'
if ($rustup -and (@(& $rustup target list --installed) -contains $target)) { Add-Check 'rust target' 'PASS' $target }
else { Add-Check 'rust target' 'FAIL' "rustup target add $target" }

# Flutter + Dart, read from the SDK's own version file: running flutter could download things.
$flutter = Find-Tool 'flutter.bat' @('C:\dev\flutter\bin\flutter.bat')
$pinned = Get-Pin (Join-Path $repo '.github\workflows\ci.yml') 'flutter-version:\s*([0-9.]+)'
if (-not $flutter) {
  Add-Check 'flutter' 'FAIL' "install Flutter $pinned (see windows\README.md)"
  Add-Check 'dart' 'FAIL' 'comes with Flutter'
} else {
  $versionFile = Join-Path (Split-Path -Parent $flutter) 'cache\flutter.version.json'
  if (Test-Path -LiteralPath $versionFile) {
    $v = Get-Content -LiteralPath $versionFile -Raw | ConvertFrom-Json
    if ($v.frameworkVersion -eq $pinned) { Add-Check 'flutter' 'PASS' $v.frameworkVersion }
    else { Add-Check 'flutter' 'WARN' "$($v.frameworkVersion); CI pins $pinned" }
    Add-Check 'dart' 'PASS' $v.dartSdkVersion
  } else {
    Add-Check 'flutter' 'FAIL' 'not set up yet: run flutter --version once'
    Add-Check 'dart' 'FAIL' 'not set up yet: run flutter --version once'
  }
}

# MSVC, CMake, Ninja
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs = $null
if (Test-Path -LiteralPath $vswhere) {
  $vs = Get-FirstLine $vswhere @('-latest', '-products', '*', '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath')
}
$link = $null
if ($vs) {
  $link = Get-ChildItem -Path (Join-Path $vs 'VC\Tools\MSVC\*\bin\Hostx64\x64\link.exe') -ErrorAction SilentlyContinue | Select-Object -Last 1
}
if ($link) { Add-Check 'MSVC build tools' 'PASS' $vs }
else { Add-Check 'MSVC build tools' 'FAIL' 'Visual Studio 2022 (Build Tools) with the Desktop development with C++ workload' }
$cmakeRoot = if ($vs) { Join-Path $vs 'Common7\IDE\CommonExtensions\Microsoft\CMake' } else { $null }
foreach ($t in @(@('cmake', 'CMake\bin\cmake.exe'), @('ninja', 'Ninja\ninja.exe'))) {
  $exe = if ($cmakeRoot) { Join-Path $cmakeRoot $t[1] } else { $null }
  if ($exe -and (Test-Path -LiteralPath $exe)) { Add-Check $t[0] 'PASS' (Get-FirstLine $exe @('--version')) }
  else { Add-Check $t[0] 'FAIL' 'Visual Studio component: C++ CMake tools for Windows' }
}
$sdk = @(Get-ChildItem -Path (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\Lib\10.*\um\x64\kernel32.lib') -ErrorAction SilentlyContinue)
if ($sdk.Count) { Add-Check 'Windows SDK' 'PASS' $sdk[-1].Directory.Parent.Parent.Name }
else { Add-Check 'Windows SDK' 'FAIL' 'comes with the C++ workload (recommended components)' }

# Developer Mode: Flutter plugins need symlinks.
$unlock = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock' -ErrorAction SilentlyContinue
if ($unlock -and $unlock.PSObject.Properties['AllowDevelopmentWithoutDevLicense'] -and $unlock.AllowDevelopmentWithoutDevLicense -eq 1) {
  Add-Check 'Developer Mode' 'PASS' 'on'
} else { Add-Check 'Developer Mode' 'FAIL' 'Settings > System > For developers (flutter build windows needs symlinks)' }

# Only needed for some work: WARN.
$wantFrb = Get-Pin (Join-Path $windowsDir 'rust\Cargo.toml') 'flutter_rust_bridge\s*=\s*"=([0-9.]+)"'
$frb = Find-Tool 'flutter_rust_bridge_codegen.exe' @((Join-Path $cargoBin 'flutter_rust_bridge_codegen.exe'))
$frbVersion = if ($frb) { Get-FirstLine $frb @('--version') } else { $null }
if ($frbVersion -and $frbVersion -match ('(^|\s)' + [regex]::Escape($wantFrb) + '$')) { Add-Check 'FRB codegen' 'PASS' $frbVersion }
else { Add-Check 'FRB codegen' 'WARN' "to change windows\rust\src\api: cargo install flutter_rust_bridge_codegen --version $wantFrb" }

$adb = Find-Tool 'adb.exe' @((Join-Path $env:LOCALAPPDATA 'Android\Sdk\platform-tools\adb.exe'))
if ($adb) { Add-Check 'adb' 'PASS' $adb } else { Add-Check 'adb' 'WARN' 'to test with a phone: Android platform-tools' }

$iscc = Find-Tool 'iscc.exe' @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe")
if ($iscc) { Add-Check 'Inno Setup' 'PASS' $iscc } else { Add-Check 'Inno Setup' 'WARN' 'for the installer: winget install JRSoftware.InnoSetup' }

# scrcpy bundle: the fetch script records the hash of the archive it verified.
$fetch = Join-Path $PSScriptRoot 'fetch-scrcpy-windows.ps1'
$scrcpyVersion = Get-Pin $fetch "\[string\]\`$Version\s*=\s*'(v[0-9.]+)'"
$scrcpyHash = Get-Pin $fetch ("'" + [regex]::Escape("$scrcpyVersion/win64") + "'\s*=\s*'([0-9a-f]{64})'")
$bundle = Join-Path $windowsDir 'windows\scrcpy'
$stamp = Join-Path $bundle 'VERSION.txt'
if (-not (Test-Path -LiteralPath (Join-Path $bundle 'scrcpy.exe'))) {
  Add-Check 'scrcpy bundle' 'WARN' 'not fetched yet: windows\scripts\fetch-scrcpy-windows.ps1 (build-windows.ps1 runs it)'
} elseif ($scrcpyHash -and (Test-Path -LiteralPath $stamp) -and
    (Get-Content -LiteralPath $stamp -Raw).Trim() -ceq "scrcpy $scrcpyVersion win64 sha256=$scrcpyHash") {
  Add-Check 'scrcpy bundle' 'PASS' "$scrcpyVersion win64, pinned hash"
} else { Add-Check 'scrcpy bundle' 'FAIL' 'not the pinned build: run windows\scripts\fetch-scrcpy-windows.ps1 again' }

$failed = @($checks | Where-Object { $_.status -eq 'FAIL' }).Count
if ($Json) { [pscustomobject]@{ ok = ($failed -eq 0); checks = $checks.ToArray() } | ConvertTo-Json -Depth 3 }
else {
  foreach ($c in $checks) { Write-Output ('{0,-4}  {1,-17} {2}' -f $c.status, $c.name, $c.detail) }
  $warned = @($checks | Where-Object { $_.status -eq 'WARN' }).Count
  Write-Output "$($checks.Count - $failed - $warned) pass, $warned warn, $failed fail"
}
if ($failed) { exit 1 }
exit 0
