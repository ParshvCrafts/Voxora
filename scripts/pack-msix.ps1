# Build the Microsoft Store package (MSIX) from a folder holding voxora.exe and its files.
# The result is unsigned: the Store signs it. Name and publisher come from Partner Center
# (Product identity), and the display name has to be the one reserved there; the defaults are for test
# machines only. The Store takes no version that starts with 0, so 0.4.0 becomes 1.4.0, 1.0.0 becomes 2.0.0.
#   powershell -File scripts/pack-msix.ps1 -App <folder> -Out voxora.msix -Version 0.4.0
param([Parameter(Mandatory)][string]$App, [Parameter(Mandatory)][string]$Out, [Parameter(Mandatory)][string]$Version,
  [string]$Name = "Voxora.Test", [string]$Publisher = "CN=Voxora Test", [string]$PublisherName = "Voxora Test", [string]$DisplayName = "Voxora")
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$v = [version]$Version; $storeVersion = "$($v.Major + 1).$($v.Minor).$($v.Build).0"
$stage = Join-Path ([IO.Path]::GetTempPath()) "voxora-msix-$PID"
New-Item -ItemType Directory -Force "$stage\Assets" | Out-Null
try {
  Copy-Item "$App\*" $stage -Recurse
  foreach ($i in 'StoreLogo', 'Square150x150Logo', 'Square44x44Logo') { Copy-Item "$root\src-tauri\icons\$i.png" "$stage\Assets" }
  $m = [IO.File]::ReadAllText("$root\src-tauri\msix\AppxManifest.xml")
  $values = @{ NAME = $Name; PUBLISHER = $Publisher; PUBLISHER_NAME = $PublisherName; VERSION = $storeVersion; DISPLAY_NAME = $DisplayName }
  foreach ($k in $values.Keys) { $m = $m.Replace("{{$k}}", [Security.SecurityElement]::Escape($values[$k])) }
  [IO.File]::WriteAllText("$stage\AppxManifest.xml", $m)
  $kit = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" | Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
  if (-not $kit) { throw "makeappx.exe not found: install the Windows SDK" }
  & $kit.FullName pack /o /d $stage /p $Out
  if ($LASTEXITCODE) { throw "makeappx failed ($LASTEXITCODE)" }
} finally { Remove-Item $stage -Recurse -Force }
