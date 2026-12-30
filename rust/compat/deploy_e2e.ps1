# C6・段階D の試験 (Windows の Actions。試験用の共有フォルダーだけを使う。本番の Start.vbs・current.txt・マスタには触らない)。
#  A. 配布 → 更新 → 途中で失敗した版では前の版で起動 → 前の版へ戻す → Python 版へ戻す
#  B. 自分の更新: ランチャーの更新の印 → 各 PC が閉じる → 新しい版を置く → 印を外す → 待ち番が新しい版で起動し直す
#  C. 段階D: 1台だけ新しいランチャーに入れ替え (設定DB の写し・ショートカット) → ほかの PC は Python 版のまま → 戻す
# Windows PowerShell 5.1 (BOM 付き UTF-8)。
param([string]$Repo, [string]$Bin, [string]$Work, [string]$Out)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms
$A = [System.Windows.Automation.AutomationElement]; $TS = [System.Windows.Automation.TreeScope]
$r = [ordered]@{}
$share = Join-Path $Work "share\業務ツール統合ランチャー"
$local = Join-Path $Work "pc1_local"
$env:BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR = $local
$env:USERNAME = "user-01"; $env:COMPUTERNAME = "PC-001"
# 共有のホーム: いまの Python 版 (リポジトリの直下) を置く。rust\ と .git は置かない
New-Item -ItemType Directory -Force $share | Out-Null
robocopy $Repo $share /E /XD rust .git .github screens package tests /NFL /NDL /NJH /NJS | Out-Null
$global:LASTEXITCODE = 0
New-Item -ItemType Directory -Force (Join-Path $share "app") | Out-Null
Copy-Item (Join-Path $Repo "rust\deploy\Start.vbs") (Join-Path $share "app\Start.vbs")
Copy-Item (Join-Path $Repo "rust\deploy\stageD\*.bat") (Join-Path $share "app")
$build = Join-Path $Work "build"; New-Item -ItemType Directory -Force $build | Out-Null
Copy-Item (Join-Path $Bin "launcher.exe"), (Join-Path $Bin "launcher-waiter.exe") $build
$cli = Join-Path $Bin "launcher-cli.exe"
function Run-Cli { param([string[]]$a) $o = & $cli --home $share --local $local @a; return ($o | Select-Object -Last 1 | ConvertFrom-Json) }
function Launchers { @(Get-CimInstance Win32_Process -Filter "Name='launcher.exe'") }
function Kill-Launchers { foreach ($p in Launchers) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }; Start-Sleep -Seconds 1; Remove-Item (Join-Path $local "runtime\launcher.lock") -ErrorAction SilentlyContinue }
function Pythons { @(Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like "*launcher.py*" -and $_.Name -like "python*" }) }
function Kill-Pythons { foreach ($p in Pythons) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }; Start-Sleep -Seconds 1; Remove-Item (Join-Path $local "runtime\launcher.lock") -ErrorAction SilentlyContinue }
function Start-New { Start-Process wscript.exe -ArgumentList ('"' + (Join-Path $share "app\Start.vbs") + '"') | Out-Null }
function Wait-Launcher($ver, $sec = 30) {
  $end = (Get-Date).AddSeconds($sec)
  while ((Get-Date) -lt $end) { foreach ($p in Launchers) { if ($p.ExecutablePath -like "*\app\$ver\launcher.exe") { return $p } }; Start-Sleep -Milliseconds 500 }
  return $null
}
function Answer-Yes($sec = 20) {
  $end = (Get-Date).AddSeconds($sec)
  while ((Get-Date) -lt $end) {
    foreach ($w in $A::RootElement.FindAll($TS::Children, [System.Windows.Automation.Condition]::TrueCondition)) {
      if ($w.Current.Name -eq "業務ツール統合ランチャー") {
        $tx = @($w.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name }) -join " "
        if ($tx -match "Yes|はい") { try { $w.SetFocus() } catch {}; Start-Sleep -Milliseconds 300; [System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); return $true }
      }
    }
    Start-Sleep -Milliseconds 400
  }
  return $false
}

# ---- A. 配布・更新・失敗した版・戻す -------------------------------------------
Run-Cli @("publish", "2.0.0", $build) | Out-Null
Run-Cli @("set-current", "2.0.0") | Out-Null
Start-New
$p = Wait-Launcher "2.0.0"
$r.A1_deploy_runs_local_copy = ($null -ne $p) -and ($p.ExecutablePath -like "$local*")
Kill-Launchers
Run-Cli @("publish", "2.0.1", $build) | Out-Null
Run-Cli @("set-current", "2.0.1") | Out-Null
Start-New
$r.A2_update_runs_new = $null -ne (Wait-Launcher "2.0.1")
Kill-Launchers
# 壊れた版 (共有に置いたあとで、ファイルの大きさが manifest と違う)
Run-Cli @("publish", "2.0.2", $build) | Out-Null
[IO.File]::AppendAllText((Join-Path $share "app\2.0.2\launcher.exe"), "broken")
[IO.File]::WriteAllText((Join-Path $share "app\current.txt"), "2.0.2")
Start-New
$p = Wait-Launcher "2.0.1"
$r.A3_broken_falls_back_to_previous = ($null -ne $p) -and ($p.CommandLine -like "*--offline*") -and -not (Test-Path (Join-Path $local "app\2.0.2"))
Kill-Launchers
Run-Cli @("set-current", "2.0.1") | Out-Null
Start-New
$p = Wait-Launcher "2.0.1"
$r.A4_rollback_to_previous = ($null -ne $p) -and -not ($p.CommandLine -like "*--offline*")
Kill-Launchers
Run-Cli @("set-current", "python") | Out-Null
Start-New
$end = (Get-Date).AddSeconds(40); while (@(Pythons).Count -eq 0 -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 500 }
$r.A5_back_to_python = @(Pythons).Count -gt 0
Get-CimInstance Win32_Process | Where-Object { $_.Name -like "*py*" -or $_.Name -like "wscript*" } | ForEach-Object { Write-Output ("proc: " + $_.ProcessId + " " + $_.Name + " :: " + $_.CommandLine) }
Write-Output ("lock: " + (Get-Content (Join-Path $local "runtime\launcher.lock") -Raw -ErrorAction SilentlyContinue))
Get-ChildItem (Join-Path $local "logs") -Recurse -Filter *.log -ErrorAction SilentlyContinue | Select-Object -Last 2 | ForEach-Object { Get-Content $_.FullName -Tail 15 -Encoding UTF8 }
Kill-Pythons

# ---- B. 自分の更新 (全 PC で閉じる → 待ち番が起動し直す) ------------------------
$master = Join-Path $Work "share\launcher_ツール管理マスタ.sqlite3"
Run-Cli @("mark-launcher", "end", $master) | Out-Null
Run-Cli @("set-setting", "tool_master", $master) | Out-Null
Run-Cli @("set-current", "2.0.1") | Out-Null
Start-New
$before = Wait-Launcher "2.0.1"
Run-Cli @("mark-launcher", "begin", $master) | Out-Null
$end = (Get-Date).AddSeconds(60); while (@(Launchers).Count -gt 0 -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 500 }
$r.B1_closes_for_update = ($null -ne $before) -and @(Launchers).Count -eq 0
$r.B2_waiter_running = @(Get-CimInstance Win32_Process -Filter "Name='launcher-waiter.exe'").Count -gt 0
Run-Cli @("publish", "2.0.3", $build) | Out-Null
Run-Cli @("set-current", "2.0.3") | Out-Null
Run-Cli @("mark-launcher", "end", $master) | Out-Null
$r.B3_restarted_with_new_version = $null -ne (Wait-Launcher "2.0.3" 60)
Kill-Launchers
Run-Cli @("set-setting", "tool_master", "") | Out-Null

# ---- C. 段階D: 1台だけ入れ替える / 戻す ------------------------------------------
Run-Cli @("set-current", "python") | Out-Null          # 共有はいまの Python 版のまま (ほかの PC)
[IO.File]::WriteAllText((Join-Path $share "app\pilot.txt"), "2.0.3")
$desk = [Environment]::GetFolderPath("Desktop")
$lnk = Join-Path $desk "launcher-switch-test.lnk"
$ws = New-Object -ComObject WScript.Shell
$s = $ws.CreateShortcut($lnk); $s.TargetPath = "C:\Windows\notepad.exe"; $s.Save()
$shapp = New-Object -ComObject Shell.Application
function Link-Obj($path) { return $shapp.Namespace((Split-Path $path)).ParseName((Split-Path $path -Leaf)).GetLink }
$lo = Link-Obj $lnk; $lo.Path = (Join-Path $share "Start.vbs"); $lo.Save()
function Link-Target($path) { return (Link-Obj $path).Path }
Start-Process wscript.exe -ArgumentList ('"' + (Join-Path $share "Start.vbs") + '"') | Out-Null
$end = (Get-Date).AddSeconds(40); while (-not (Test-Path (Join-Path $local "runtime\launcher.lock")) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 500 }
Start-Sleep -Seconds 3
$r.C0_python_running_before = @(Pythons).Count -gt 0
$bat = Join-Path $share "app\この PC を新しいランチャーにする.bat"
$sw = Start-Process cmd.exe -ArgumentList @("/c", "`"`"$bat`" --quiet`"") -PassThru
$sw.WaitForExit(90000) | Out-Null
$r.C1_switch_finished = $sw.HasExited -and $sw.ExitCode -eq 0
Write-Output ("switch error: " + (Get-Content (Join-Path $local "logs\switch_error.txt") -Raw -Encoding UTF8 -ErrorAction SilentlyContinue))
$p = Wait-Launcher "2.0.3" 40
$r.C2_this_pc_runs_new = ($null -ne $p) -and @(Pythons).Count -eq 0
$r.C3_settings_db_backed_up = @(Get-ChildItem (Join-Path $local "backup") -Filter "launcher_入れ替え前_*.db" -ErrorAction SilentlyContinue).Count -gt 0
$r.C4_shortcut_points_to_new = ((Link-Target $lnk) -like "*\app\Start.vbs")
$r.C5_shared_current_unchanged = ([IO.File]::ReadAllText((Join-Path $share "app\current.txt")).Trim() -eq "python")
# ほかの PC (別のローカル): いまの Python 版のまま
$env:BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR = Join-Path $Work "pc2_local"
Start-Process wscript.exe -ArgumentList ('"' + (Join-Path $share "app\Start.vbs") + '"') | Out-Null
$end = (Get-Date).AddSeconds(40); while (@(Pythons).Count -eq 0 -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 500 }
$r.C6_other_pc_stays_python = @(Pythons).Count -gt 0
foreach ($q in Pythons) { Stop-Process -Id $q.ProcessId -Force -ErrorAction SilentlyContinue }
$env:BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR = $local
# 戻す
$back = Join-Path $share "app\この PC を元のランチャーに戻す.bat"
$sw = Start-Process cmd.exe -ArgumentList @("/c", "`"`"$back`" --quiet`"") -PassThru
$sw.WaitForExit(90000) | Out-Null
$r.C7_back_finished = $sw.HasExited -and $sw.ExitCode -eq 0
Write-Output ("back error: " + (Get-Content (Join-Path $local "logs\switch_error.txt") -Raw -Encoding UTF8 -ErrorAction SilentlyContinue))
foreach ($q in Launchers) { Write-Output ("still: " + $q.ProcessId + " " + $q.CommandLine) }
$end = (Get-Date).AddSeconds(40); while (@(Pythons).Count -eq 0 -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 500 }
$r.C8_back_to_python = (@(Pythons).Count -gt 0) -and (@(Launchers).Count -eq 0)
$r.C9_shortcut_restored = ((Link-Target $lnk) -eq (Join-Path $share "Start.vbs"))
$r.C10_local_override_removed = -not (Test-Path (Join-Path $local "app\current_local.txt"))
Kill-Pythons; Kill-Launchers
Remove-Item $lnk -ErrorAction SilentlyContinue
$r | ConvertTo-Json | Set-Content -Path $Out -Encoding UTF8
$r.GetEnumerator() | ForEach-Object { Write-Output ("{0} {1}" -f ($(if ($_.Value) { "OK " } else { "NG " })), $_.Key) }
if (@($r.Values | Where-Object { -not $_ }).Count -gt 0) { exit 1 }
