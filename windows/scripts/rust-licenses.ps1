# Writes the license texts of every Rust library in the Windows build to one file. No network: cargo has them already.
#   powershell -ExecutionPolicy Bypass -File scripts\rust-licenses.ps1 -Destination build\THIRD-PARTY-RUST.txt
param([Parameter(Mandatory = $true)][string]$Destination)
$ErrorActionPreference = 'Stop'
$manifest = Join-Path (Split-Path -Parent $PSScriptRoot) 'rust\Cargo.toml'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$json = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc --manifest-path $manifest
if ($LASTEXITCODE) { throw "cargo metadata failed (exit $LASTEXITCODE)" }
$meta = ($json -join '') | ConvertFrom-Json
$used = @{}
foreach ($n in $meta.resolve.nodes) { $used[$n.id] = $true }

$out = New-Object Text.StringBuilder
[void]$out.AppendLine('Conduit for Windows contains these Rust libraries. Each is under its own license.')
$none = @()
# No source: our own crates.
foreach ($p in ($meta.packages | Where-Object { $_.source -and $used[$_.id] } | Sort-Object name, version)) {
  [void]$out.AppendLine("`r`n$('=' * 100)`r`n$($p.name) $($p.version)  ($($p.license))  $($p.repository)`r`n")
  $files = @(Get-ChildItem (Split-Path -Parent $p.manifest_path) -File | Where-Object { $_.Name -match '^(LICENSE|LICENCE|COPYING|NOTICE|UNLICENSE)' })
  if (-not $files) { $none += $p.name }
  foreach ($f in $files) { [void]$out.AppendLine([IO.File]::ReadAllText($f.FullName)) }
}
$path = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
[IO.File]::WriteAllText($path, $out.ToString(), (New-Object Text.UTF8Encoding $false))
Write-Host "Licenses: $path"
if ($none) { Write-Host "Without a license file of their own (named with their license): $($none -join ', ')" }
