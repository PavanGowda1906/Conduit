<#
.SYNOPSIS
  Prints the USB serial of the one phone Conduit's Windows scripts and live checks may address.

  A serial is eligible only when its `adb devices -l` line
    - is in state `device`,
    - has a `model:` field (ADB gadgets such as an Arduino have none),
    - has a `usb:` field; adb on Windows may leave it out, then Windows must have a USB device with exactly
      this serial number plugged in,
    - is not `host:port` (so never :5555), not a 127.0.0.1: bridge serial, not an mDNS / TLS serial,
      and contains only [A-Za-z0-9._-], at most 64 characters,
  and `adb -s <serial> shell pm path com.conduit.companion` prints a `package:` line.
  CONDUIT_PHONE_SERIAL (then ANDROID_SERIAL) pins the choice; the pinned serial must still pass every
  check. Zero or several matches mean "no phone": there is never a fallback to plain `adb` or to the
  first listed device. Same rules as linux/scripts/probes/phone-serial.sh.

  Only `adb devices -l` and `adb -s <serial> shell pm path ...` are ever run. Only the chosen serial is
  printed; errors never name a serial.

  Exit codes: 0 one phone (serial on stdout), 1 no phone, 2 several phones, 3 adb missing or not answering.

.EXAMPLE
  $env:CONDUIT_PHONE_SERIAL = powershell -ExecutionPolicy Bypass -File windows\scripts\phone-serial.ps1
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File windows\scripts\phone-serial.ps1 -SelfTest   # no adb, no phone
#>
param([switch]$SelfTest)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$Package = 'com.conduit.companion'

# Asks Windows, not the device. No answer counts as no. Same rule as rust/host/src/usb_bus.rs.
function Test-PluggedIn([string]$Serial) {
  try { $ids = @(Get-PnpDevice -PresentOnly -ErrorAction Stop | ForEach-Object { $_.InstanceId }) } catch { return $false }
  return [bool]@($ids | Where-Object { $_ -match '^USB\\VID_[^\\]+\\([^\\&]+)$' -and $Matches[1] -ceq $Serial })
}

function Get-EligibleSerial([string]$Listing, [scriptblock]$PluggedIn) {
  foreach ($line in ($Listing -split "\r?\n")) {
    $parts = @($line.Trim() -split '\s+')
    if ($parts.Count -lt 3 -or $parts[1] -cne 'device') { continue }
    $serial = $parts[0]
    $fields = @($parts[2..($parts.Count - 1)])
    if (-not @($fields | Where-Object { $_ -cmatch '^model:.' })) { continue }
    if ($serial -match '\._tcp') { continue }                      # mDNS / TLS serials
    if ($serial -match '^127\.0\.0\.1') { continue }
    if ($serial -cnotmatch '\A[A-Za-z0-9._-]{1,64}\z') { continue } # no ':' either: never host:port
    if (-not @($fields | Where-Object { $_ -cmatch '^usb:.' }) -and -not (& $PluggedIn $serial)) { continue }
    $serial
  }
}

# Returns @{ Code; Serial; Message }. $HasCompanion takes a serial and returns a boolean.
function Resolve-PhoneSerial([string]$Listing, [string]$Pinned, [scriptblock]$HasCompanion, [scriptblock]$PluggedIn) {
  $eligible = @(Get-EligibleSerial $Listing $PluggedIn)
  if ($Pinned) {
    if ($eligible -cnotcontains $Pinned) {
      return @{ Code = 1; Serial = ''; Message = 'the pinned serial is not an attached USB Android phone in state "device"' }
    }
    $eligible = @($Pinned)
  }
  $found = @($eligible | Where-Object { & $HasCompanion $_ })
  if ($found.Count -eq 1) { return @{ Code = 0; Serial = $found[0]; Message = '' } }
  if ($found.Count -eq 0) {
    return @{ Code = 1; Serial = ''; Message = "no USB phone with $Package installed" }
  }
  return @{ Code = 2; Serial = ''; Message = "$($found.Count) USB phones have $Package installed; set CONDUIT_PHONE_SERIAL" }
}

function Find-Adb {
  $candidates = @()
  if ($env:CONDUIT_ADB) { $candidates += $env:CONDUIT_ADB }
  if ($env:LOCALAPPDATA) { $candidates += (Join-Path $env:LOCALAPPDATA 'Android\Sdk\platform-tools\adb.exe') }
  foreach ($dir in ($env:PATH -split ';')) {
    # Absolute local folders only: an empty or relative entry would search the current folder.
    if ($dir -match '^[A-Za-z]:[\\/]') { $candidates += ($dir.TrimEnd('\', '/') + '\adb.exe') }
  }
  foreach ($c in $candidates) { if (Test-Path -LiteralPath $c -PathType Leaf) { return $c } }
  return $null
}

# Runs adb without a console window; $null on a timeout. Callers pass fixed words and validated serials only,
# so joining with spaces is exact (Windows PowerShell 5.1 has no ProcessStartInfo.ArgumentList).
function Invoke-Adb([string]$Adb, [string[]]$Arguments) {
  foreach ($a in $Arguments) { if ($a -cnotmatch '\A[A-Za-z0-9._-]+\z') { throw 'unexpected adb argument' } }
  $info = New-Object System.Diagnostics.ProcessStartInfo
  $info.FileName = $Adb
  $info.Arguments = $Arguments -join ' '
  $info.UseShellExecute = $false
  $info.CreateNoWindow = $true
  $info.RedirectStandardOutput = $true
  $process = [System.Diagnostics.Process]::Start($info)
  try {
    $read = $process.StandardOutput.ReadToEndAsync()
    if (-not $process.WaitForExit(10000)) { $process.Kill(); return $null }
    if (-not $read.Wait(2000)) { return $null }
    return $read.Result
  } finally { $process.Dispose() }
}

function Invoke-SelfTest {
  $script:pass = 0
  $script:fail = 0
  function Check([string]$Name, [int]$Code, [string]$Serial, [string]$Pinned, [string[]]$Installed, [string[]]$Lines, [string[]]$Plugged = @()) {
    $listing = (@('List of devices attached') + $Lines) -join "`r`n"
    $r = Resolve-PhoneSerial $listing $Pinned { param($s) $Installed -ccontains $s }.GetNewClosure() { param($s) $Plugged -ccontains $s }.GetNewClosure()
    if ($r.Code -eq $Code -and $r.Serial -ceq $Serial) { $script:pass++; Write-Host "ok    $Name" }
    else { $script:fail++; Write-Host "FAIL  $Name (code $($r.Code), want $Code)" }
  }
  $one = 'TESTSERIAL01   device usb:1-2 product:x model:Phone_A device:x transport_id:3'
  $two = 'TESTSERIAL02   device usb:1-3 product:x model:Phone_B device:x transport_id:4'
  $gadget = 'TESTGADGET01   device usb:1-4 transport_id:5'
  $tcp = '192.0.2.20:5555 device product:x model:Phone_A device:x transport_id:6'
  $tcpUsb = '192.0.2.20:41234 device usb:1-2 product:x model:Phone_A transport_id:7'
  $bridge = '127.0.0.1:50123 device usb:0 product:x model:Phone_A transport_id:8'
  $mdns = 'adb-TESTSERIAL01-AbCdEf._adb-tls-connect._tcp device usb:1-2 model:Phone_A transport_id:9'
  $unauthorized = 'TESTSERIAL03   unauthorized usb:1-5 model:Phone_A transport_id:10'
  $offline = 'TESTSERIAL04   offline usb:1-6 model:Phone_A transport_id:11'
  $odd = 'TEST$SERIAL5   device usb:1-7 model:Phone_A transport_id:12'
  $all = @('TESTSERIAL01', 'TESTSERIAL02', 'TESTGADGET01', '192.0.2.20:5555', '192.0.2.20:41234', '127.0.0.1:50123',
    'adb-TESTSERIAL01-AbCdEf._adb-tls-connect._tcp', 'TESTSERIAL03', 'TESTSERIAL04', 'TEST$SERIAL5')

  Check 'empty list' 1 '' '' $all @()
  Check 'one phone' 0 'TESTSERIAL01' '' $all @($one)
  Check 'phone without the companion' 1 '' '' @() @($one)
  Check 'gadget without model:' 1 '' '' $all @($gadget)
  Check 'phone plus gadget' 0 'TESTSERIAL01' '' $all @($one, $gadget)
  Check 'host:5555 excluded' 1 '' '' $all @($tcp)
  Check 'host:port with usb: excluded' 1 '' '' $all @($tcpUsb)
  Check '127.0.0.1 bridge excluded' 1 '' '' $all @($bridge)
  Check 'mDNS serial excluded' 1 '' '' $all @($mdns)
  Check 'unauthorized and offline excluded' 1 '' '' $all @($unauthorized, $offline)
  Check 'odd characters excluded' 1 '' '' $all @($odd)
  Check 'phone among network serials' 0 'TESTSERIAL01' '' $all @($tcp, $one, $bridge, $mdns)
  Check 'two phones mean no phone' 2 '' '' $all @($one, $two)
  Check 'one of two has the companion' 0 'TESTSERIAL02' '' @('TESTSERIAL02') @($one, $two)
  Check 'pin picks among two' 0 'TESTSERIAL02' 'TESTSERIAL02' $all @($one, $two)
  Check 'pin not attached: no fallback' 1 '' 'TESTSERIAL09' $all @($one)
  Check 'pin differing in case: no match' 1 '' 'testserial01' $all @($one)
  Check 'pinned bridge serial refused' 1 '' '127.0.0.1:50123' $all @($bridge)
  Check 'pinned :5555 serial refused' 1 '' '192.0.2.20:5555' $all @($tcp)
  Check 'pinned gadget refused' 1 '' 'TESTGADGET01' $all @($gadget)
  Check 'pin without the companion' 1 '' 'TESTSERIAL01' @() @($one)

  # adb on Windows may leave out `usb:`.
  $bare = 'TESTSERIAL01   device product:x model:Phone_A device:x transport_id:3'
  Check 'no usb:, but plugged in' 0 'TESTSERIAL01' '' $all @($bare) @('TESTSERIAL01')
  Check 'no usb:, not plugged in' 1 '' '' $all @($bare)
  Check 'no usb:, another serial plugged in' 1 '' '' $all @($bare) @('testserial01', 'TESTSERIAL02')
  Check 'network serials stay out' 1 '' '' $all @($tcp, $bridge, $mdns) $all
  Check 'gadget stays out' 1 '' '' $all @('TESTGADGET01 device transport_id:5') $all

  Write-Host "$script:pass passed, $script:fail failed"
  if ($script:fail) { return 1 }
  return 0
}

if ($SelfTest) { exit (Invoke-SelfTest) }

$adb = Find-Adb
if (-not $adb) { [Console]::Error.WriteLine('error: adb not found (install Android platform-tools or set CONDUIT_ADB)'); exit 3 }
$listing = Invoke-Adb $adb @('devices', '-l')
if ($null -eq $listing) { [Console]::Error.WriteLine('error: adb did not answer'); exit 3 }
$pinned = if ($env:CONDUIT_PHONE_SERIAL) { $env:CONDUIT_PHONE_SERIAL } else { "$env:ANDROID_SERIAL" }
$result = Resolve-PhoneSerial $listing $pinned {
  param($serial)
  "$(Invoke-Adb $adb @('-s', $serial, 'shell', 'pm', 'path', $Package))" -match '(?m)^package:'
} { param($serial) Test-PluggedIn $serial }
if ($result.Code) { [Console]::Error.WriteLine("error: $($result.Message)"); exit $result.Code }
Write-Output $result.Serial
exit 0
