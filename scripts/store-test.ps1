# The parts of the Store package test that a user does in Windows itself. Only for throwaway
# computers (.github/workflows/clean-machine.yml): it installs a test certificate and ends Voxora.
#   scripts\store-test.ps1 install   sign, install, start; answer the questions
#   scripts\store-test.ps1 after     autostart, second start, leave the installer version, uninstall
param([Parameter(Mandatory)][ValidateSet('install', 'after')][string]$Step)
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'only for CI machines' }
$script:failed = 0
function Check([string]$name, [bool]$ok, $detail) { "$(if ($ok) { 'PASS' } else { $script:failed++; 'FAIL' }) ${name}: $detail" }
function Until([int]$seconds, [scriptblock]$f) { $end = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $end) { try { if (& $f) { return $true } } catch {}; Start-Sleep -Milliseconds 500 }; $false }
function Shot($name) { Add-Type -AssemblyName System.Windows.Forms, System.Drawing; New-Item -ItemType Directory -Force shots | Out-Null
  $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $bmp = New-Object Drawing.Bitmap $b.Width, $b.Height
  [Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size); $bmp.Save("$PWD\shots\$name.png") }
function Running { @(Get-Process voxora -EA SilentlyContinue | ForEach-Object Path) }
function Start-Store { explorer.exe "shell:AppsFolder\$($script:p.PackageFamilyName)!Voxora" }
function Healthy { foreach ($port in 18181, 18080) { if ((Invoke-WebRequest "http://127.0.0.1:$port/health" -TimeoutSec 2 -UseBasicParsing).StatusCode -ne 200) { return $false } }; $true }
$old = "$env:LOCALAPPDATA\Voxora"; $upgrade = $env:BEFORE -eq 'installer'

if ($Step -eq 'install') {
  $msix = (Get-Item dl\voxora-test.msix).FullName; "package: $([int]((Get-Item $msix).Length / 1MB)) MB"
  $c = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=Voxora Test' -CertStoreLocation Cert:\CurrentUser\My
  Export-Certificate -Cert $c -FilePath t.cer | Out-Null; Import-Certificate t.cer -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
  & (Get-Item "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe")[-1].FullName sign /fd SHA256 /sha1 $c.Thumbprint $msix
  if ($LASTEXITCODE) { throw 'signing failed' }
  Add-AppxPackage $msix; $p = Get-AppxPackage Voxora.Test
  Start-Store
  if ($upgrade) {
    Add-Type 'using System; using System.Runtime.InteropServices; public static class W {
      [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
      [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
      [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l); }'
    $asked = Until 30 { $script:box = [W]::FindWindow('#32770', 'Voxora'); $script:box -ne [IntPtr]::Zero }
    Start-Sleep 1; Shot '0-question'
    Check 'asks before it closes the other version' ($asked -and (Running) -contains "$old\voxora.exe") "$(Running)"
    $before = (Get-FileHash "$old\settings.json").Hash
    [void][W]::PostMessage([W]::GetDlgItem($box, 6), 0xF5, [IntPtr]::Zero, [IntPtr]::Zero)   # click Yes
  }
  $up = Until 60 { $r = @(Running); $r.Count -eq 1 -and $r[0] -like '*\WindowsApps\*' }
  Check 'only the Store version runs' $up "$(Running)"
  Start-Sleep 8; Shot '0-started'
  $taken = @(Select-String 'is taken' "$env:LOCALAPPDATA\Packages\$($p.PackageFamilyName)\LocalState\Voxora\logs\voxora*.log")
  Check 'waited for the engines of the other version' ($taken.Count -eq 0) "$($taken.Line)"
  # The user's answer to "Let Voxora access your microphone?", which nobody can click here.
  $k = "HKCU:\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\$($p.PackageFamilyName)"
  "microphone answer before: $((Get-ItemProperty $k -EA SilentlyContinue).Value)"
  New-Item $k -Force | Out-Null; Set-ItemProperty $k Value Allow
  $new = "$env:LOCALAPPDATA\Packages\$($p.PackageFamilyName)\LocalState\Voxora"
  Check 'keeps its data in its own folder' (Test-Path $new) $new
  if ($upgrade) {
    Check 'the old settings are untouched' ((Get-FileHash "$old\settings.json").Hash -eq $before) "$old\settings.json"
    $links = @(Get-ChildItem "$new\models" -File | Where-Object { @(fsutil hardlink list $_.FullName).Count -gt 1 })
    Check 'the models came along without a copy' ($links.Count -ge 3) "$($links.Name)"
  } else { Check 'nothing outside its own folder' (-not (Test-Path $old)) $old }
} else {
  $p = Get-AppxPackage Voxora.Test
  $task = "HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData\$($p.PackageFamilyName)\VoxoraStartup"
  $on = Until 20 { (Get-ItemProperty $task).State -eq 2 }
  Check 'starts with Windows, as chosen on the setup page' $on "state $((Get-ItemProperty $task -EA SilentlyContinue).State)"
  $first = @(Get-Process voxora).Id; Start-Store; Start-Sleep 5; $now = @(Get-Process voxora).Id
  Check 'a second start changes nothing' ($first.Count -eq 1 -and "$first" -eq "$now") "process $first, then $now"
  Stop-Process -Name voxora -Force; Start-Sleep 3
  Check 'no engine left behind' (@(Get-Process whisper-server, llama-server -EA SilentlyContinue).Count -eq 0) ''
  if ($upgrade) {
    # At login Windows may start both. The one with the current history has to win, without a question.
    Start-Process "$old\voxora.exe" '--minimized'; Start-Sleep 5
    Check 'the old version is running again' ((Running) -contains "$old\voxora.exe") "$(Running)"
    Invoke-CommandInDesktopPackage -PackageFamilyName $p.PackageFamilyName -AppId Voxora -Command "$($p.InstallLocation)\voxora.exe" -Args '--minimized'
    $won = Until 30 { $r = @(Running); $r.Count -eq 1 -and $r[0] -like '*\WindowsApps\*' }
    Check 'at login the Store version takes over from the old one' $won "$(Running)"
    Stop-Process -Name voxora -Force; Start-Sleep 3
    Start-Process "$old\uninstall.exe" '/S' -Wait; Start-Sleep 5
    Check 'the installer version is gone' (-not (Test-Path "$old\voxora.exe")) $old
    Remove-Item $old -Recurse -Force   # what the uninstall help tells people to do
  }
  Start-Store
  Check 'the engines start again' (Until 120 { Healthy }) "$(Running)"
  New-Item -ItemType Directory kept-logs | Out-Null
  Copy-Item "$env:LOCALAPPDATA\Packages\$($p.PackageFamilyName)\LocalState\Voxora\logs\*" kept-logs
  Stop-Process -Name voxora -Force; Start-Sleep 3
  Remove-AppxPackage $p.PackageFullName; Start-Sleep 3
  Check 'uninstalling removes everything' (-not (Test-Path "$env:LOCALAPPDATA\Packages\$($p.PackageFamilyName)")) $p.PackageFamilyName
}
exit $script:failed
