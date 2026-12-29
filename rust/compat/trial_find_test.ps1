# C5: 試しの起動が、いまのランチャーの場所を記録から見つけ、閉じてよいかを聞き、閉じてから始め、
# 終わったら起動し直すかを確かめる (Actions の試験。作り物のフォルダーだけ)。Windows PowerShell 5.1 (BOM 付き UTF-8)。
param([string]$Exe)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$root = "$env:RUNNER_TEMP\findtest"
$home2 = "$root\share\launcher folder"
$local = "$root\real_local"
New-Item -ItemType Directory -Force $home2, "$local\runtime", "$local\logs\launcher", "$local\data" | Out-Null
Set-Content "$home2\launcher.py" "# dummy" -Encoding ASCII
$marker = "$root\restarted.txt"
Set-Content "$home2\Start.vbs" ("CreateObject(`"Scripting.FileSystemObject`").CreateTextFile(`"" + $marker + "`").Close") -Encoding ASCII
# the current launcher's log line (the trial finds the folder from it)
[IO.File]::WriteAllText("$local\logs\launcher\launcher_PC-001_20261227.log", "2026/12/27 09:00:00 | launcher | INFO | アプリ本体: $home2`r`n", (New-Object Text.UTF8Encoding $false))
# a running "current launcher" holding the lock (app_root left empty so the log is used)
$dummy = Start-Process python -ArgumentList @("-c", "`"import time; time.sleep(600)`"") -PassThru
Start-Sleep -Seconds 2
$start = [double]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() / 1000.0)
$lock = @{ app_id = "nlm.business-tools-launcher"; pid = $dummy.Id; started_at = $start; python = "python"; app_root = "" } | ConvertTo-Json
[IO.File]::WriteAllText("$local\runtime\launcher.lock", $lock)
$p = Start-Process -FilePath $Exe -ArgumentList @("--trial", "--local", "`"$local`"", "--trial-dir", "`"$root\trial`"") -PassThru
$A = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
function Find-Button($name) {
  $c = New-Object System.Windows.Automation.AndCondition(
    (New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, $name)),
    (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)))
  foreach ($w in $A::RootElement.FindAll($TS::Children, [System.Windows.Automation.Condition]::TrueCondition)) {
    $e = $w.FindFirst($TS::Descendants, $c)
    if ($e) { return $e }
  }
  return $null
}
function Press-Element($e) {
  $ip = $null
  if ($e.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$ip)) { $ip.Invoke(); return }
  $r = $e.Current.BoundingRectangle
  [Mouse]::Click([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2))
}
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Mouse {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, IntPtr e);
  public static void Click(int x, int y) { SetCursorPos(x, y); System.Threading.Thread.Sleep(80); mouse_event(2, 0, 0, 0, IntPtr.Zero); mouse_event(4, 0, 0, 0, IntPtr.Zero); }
}
"@
$btn = $null; $end = (Get-Date).AddSeconds(20)
while (-not $btn -and (Get-Date) -lt $end) { $btn = Find-Button "はい(Y)"; if (-not $btn) { $btn = Find-Button "はい" }; if (-not $btn) { $btn = Find-Button "Yes" }; Start-Sleep -Milliseconds 400 }
$asked = $false
foreach ($w in $A::RootElement.FindAll($TS::Children, [System.Windows.Automation.Condition]::TrueCondition)) { $tx = @($w.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name }) -join " "; if ($tx -like "*閉じてよいですか*") { $asked = $true } }
Write-Output ("yes button found: " + ($null -ne $btn))
if ($btn) { try { Press-Element $btn } catch { Write-Output ("press failed: " + $_) } }
Start-Sleep -Seconds 2
if (-not $dummy.HasExited) {
  # 確かめの窓を前に出して Enter (既定のボタンは「はい」)
  Add-Type -AssemblyName System.Windows.Forms
  foreach ($w in $A::RootElement.FindAll($TS::Children, [System.Windows.Automation.Condition]::TrueCondition)) {
    if ($w.Current.Name -eq "業務ツール統合ランチャー") { try { $w.SetFocus() } catch {}; Start-Sleep -Milliseconds 300; [System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Write-Output "sent Enter" }
  }
}
$end = (Get-Date).AddSeconds(15)
while (-not $dummy.HasExited -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 400 }
$closed = $dummy.HasExited
foreach ($w in $A::RootElement.FindAll($TS::Children, [System.Windows.Automation.Condition]::TrueCondition)) {
  $texts = @($w.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name } | Where-Object { $_ }) -join " | "
  Write-Output ("window: " + $w.Current.Name + " :: " + $texts.Substring(0, [Math]::Min(400, $texts.Length)))
}
Write-Output ("dummy pid " + $dummy.Id + " exited " + $dummy.HasExited)
Get-Process -Id $dummy.Id -ErrorAction SilentlyContinue | Format-List Id, ProcessName, Path, StartTime
$quit = $null; $end = (Get-Date).AddSeconds(20)
while (-not $quit -and (Get-Date) -lt $end) { $quit = Find-Button "終了"; Start-Sleep -Milliseconds 400 }
if ($quit) { Press-Element $quit }
$end = (Get-Date).AddSeconds(15)
while (-not (Test-Path $marker) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 400 }
$restarted = Test-Path $marker
Write-Output ("quit button found: " + ($null -ne $quit))
Write-Output ("readme: " + [IO.File]::ReadAllText("$root\trial\README_試し.txt", [Text.Encoding]::UTF8))
Write-Output ("home2: " + $home2 + " vbs " + (Test-Path "$home2\Start.vbs"))
Get-Content "$home2\Start.vbs"
foreach ($w in $A::RootElement.FindAll($TS::Children, [System.Windows.Automation.Condition]::TrueCondition)) { Write-Output ("after: " + $w.Current.Name) }
Get-ChildItem "$root\trial" -Recurse -ErrorAction SilentlyContinue | Select-Object -First 30 | ForEach-Object { Write-Output ("file: " + $_.FullName) }
Get-ChildItem "$root\trial\local\logs" -Recurse -Filter *.log -ErrorAction SilentlyContinue | ForEach-Object { Get-Content $_.FullName -Encoding UTF8 }
$copied = Test-Path "$root\trial\README_試し.txt"
$foundHome = (Get-Content "$root\trial\README_試し.txt" -Encoding UTF8 -Raw) -like "*launcher folder*"
Write-Output "asked to close the current launcher: $asked"
Write-Output "current launcher closed: $closed"
Write-Output "found the current launcher folder from its log: $foundHome"
Write-Output "restarted the current launcher after the trial: $restarted"
if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
if (-not $dummy.HasExited) { Stop-Process -Id $dummy.Id -Force }
if (-not ($asked -and $closed -and $restarted -and $copied -and $foundHome)) { throw "trial start check failed" }
