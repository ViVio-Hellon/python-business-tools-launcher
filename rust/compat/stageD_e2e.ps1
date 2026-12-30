# 段階D の試験: zip を展開 → 共有に置く → 入れ替え → 戻し を、bat を実際に実行して通す (Windows の Actions・試験用の共有だけ)。
# 日本語と空白を含むフォルダー名と、\\localhost\ の共有 (UNC) の両方で。守り (失敗の場面) も確かめる。
# Windows PowerShell 5.1 (BOM 付き UTF-8)。
param([string]$Repo, [string]$Zip, [string]$Work, [string]$Out)
$ErrorActionPreference = "Stop"
$r = [ordered]@{}
$kit = Join-Path $Work "展開 した zip"
Expand-Archive -Path $Zip -DestinationPath $kit -Force
$env:USERNAME = "user-01"; $env:COMPUTERNAME = "PC-001"
$ws = New-Object -ComObject WScript.Shell
$shapp = New-Object -ComObject Shell.Application
function Link-Obj($path) { return $shapp.Namespace((Split-Path $path)).ParseName((Split-Path $path -Leaf)).GetLink }
function Link-Target($path) { return (Link-Obj $path).Path }
function Pythons { ,@(Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like "*launcher.py*" -and $_.Name -like "python*" }) }
function Launchers { ,@(Get-CimInstance Win32_Process -Filter "Name='launcher.exe'") }
function Kill-All($local) {
  foreach ($q in (Pythons) + (Launchers)) { Stop-Process -Id $q.ProcessId -Force -ErrorAction SilentlyContinue }
  Start-Sleep -Seconds 1; Remove-Item (Join-Path $local "runtime\launcher.lock") -ErrorAction SilentlyContinue
}
function Run-Bat($bat, [string[]]$extra = @()) {
  $args2 = @("/c", ('"' + '"' + $bat + '" --quiet ' + ($extra -join " ") + '"'))
  $p = Start-Process cmd.exe -ArgumentList $args2 -PassThru -WindowStyle Hidden
  $p.WaitForExit(120000) | Out-Null
  $res = Get-Content (Join-Path $kit "共有に置く_結果.txt") -Raw -Encoding UTF8 -ErrorAction SilentlyContinue
  $sw = Get-Content (Join-Path $env:BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR "logs\switch_error.txt") -Raw -Encoding UTF8 -ErrorAction SilentlyContinue
  Write-Host ("bat: " + (Split-Path $bat -Leaf) + " fail=" + $env:BTL_TEST_FAIL + " code=" + $p.ExitCode + " place=" + $res + " switch=" + $sw)
  Remove-Item (Join-Path $kit "共有に置く_結果.txt"), (Join-Path $env:BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR "logs\switch_error.txt") -ErrorAction SilentlyContinue
  return $p.ExitCode
}
function Wait-Until($block, $sec = 40) { $end = (Get-Date).AddSeconds($sec); while ((Get-Date) -lt $end) { if (& $block) { return $true }; Start-Sleep -Milliseconds 500 }; return $false }
function Make-Share($dir) {
  New-Item -ItemType Directory -Force $dir | Out-Null
  robocopy $Repo $dir /E /XD rust .git .github screens package tests /NFL /NDL /NJH /NJS | Out-Null
  $global:LASTEXITCODE = 0
}

function Test-Variant($name, $share, $local) {
  $env:BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR = $local
  New-Item -ItemType Directory -Force $local | Out-Null
  $rootVbsHash = (Get-FileHash (Join-Path $share "Start.vbs")).Hash
  $lnk = Join-Path ([Environment]::GetFolderPath("Desktop")) ("launcher-" + $name + ".lnk")
  $s = $ws.CreateShortcut($lnk); $s.TargetPath = "C:\Windows\notepad.exe"; $s.Save()
  $lo = Link-Obj $lnk; $lo.Path = (Join-Path $share "Start.vbs"); $lo.Save()
  # いまのランチャー (Python 版) を起動 (置き場所の自動検出はこのロックから)
  Start-Process wscript.exe -ArgumentList ('"' + (Join-Path $share "Start.vbs") + '"') | Out-Null
  Wait-Until { Test-Path (Join-Path $local "runtime\launcher.lock") } | Out-Null
  Start-Sleep -Seconds 3
  $placeBat = Join-Path $kit "共有に置く.bat"
  $app = Join-Path $share "app"
  # 置く途中で失敗 → 片付ける
  $env:BTL_TEST_FAIL = "place"
  $code = Run-Bat $placeBat
  $env:BTL_TEST_FAIL = ""
  $r["$name.place_fail_cleans_up"] = ($code -ne 0) -and -not (Test-Path $app)
  # 置く (自動で見つける)
  $code = Run-Bat $placeBat
  $ver = (Get-Content (Join-Path $app "pilot.txt") -ErrorAction SilentlyContinue)
  $r["$name.place_ok"] = ($code -eq 0) -and (Test-Path (Join-Path $app "$ver\manifest.txt")) -and (Test-Path (Join-Path $app "Start.vbs")) -and (Test-Path (Join-Path $app "この PC を新しいランチャーにする.bat"))
  $r["$name.place_no_current_txt"] = -not (Test-Path (Join-Path $app "current.txt"))
  $r["$name.place_root_start_vbs_unchanged"] = (Get-FileHash (Join-Path $share "Start.vbs")).Hash -eq $rootVbsHash
  $code = Run-Bat $placeBat
  $r["$name.place_twice_ok"] = $code -eq 0 -and (Test-Path (Join-Path $app "$ver\manifest.txt"))
  $switchBat = Join-Path $app "この PC を新しいランチャーにする.bat"
  $clean = { -not (Test-Path (Join-Path $local "app\current_local.txt")) -and ((Link-Target $lnk) -eq (Join-Path $share "Start.vbs")) }
  # pilot.txt が無い → 何も変えない
  Rename-Item (Join-Path $app "pilot.txt") "pilot.bak"
  $code = Run-Bat $switchBat
  Rename-Item (Join-Path $app "pilot.bak") "pilot.txt"
  $r["$name.no_pilot_changes_nothing"] = ($code -ne 0) -and (& $clean) -and ((Pythons).Count -gt 0)
  # 版のフォルダーが無い → 何も変えない
  [IO.File]::WriteAllText((Join-Path $app "pilot.txt"), "9.9.9")
  $code = Run-Bat $switchBat
  [IO.File]::WriteAllText((Join-Path $app "pilot.txt"), $ver)
  $r["$name.no_version_changes_nothing"] = ($code -ne 0) -and (& $clean) -and ((Pythons).Count -gt 0)
  # 設定DB の写しが取れない → 入れ替えない
  $env:BTL_TEST_FAIL = "backup"
  $code = Run-Bat $switchBat
  $env:BTL_TEST_FAIL = ""
  $r["$name.backup_fail_stops"] = ($code -ne 0) -and (& $clean) -and ((Pythons).Count -gt 0)
  # 途中で失敗 (ショートカットを書き換えたあと) → 元に戻す・いまのランチャーを起動し直す
  $env:BTL_TEST_FAIL = "shortcuts"
  $code = Run-Bat $switchBat
  $env:BTL_TEST_FAIL = ""
  $r["$name.midway_fail_restores"] = ($code -ne 0) -and (& $clean) -and (Wait-Until { (Pythons).Count -gt 0 } 40)
  # 入れ替え
  $code = Run-Bat $switchBat
  $r["$name.switch_ok"] = ($code -eq 0) -and (Wait-Until { foreach ($q in (Launchers)) { if ($q.ExecutablePath -like "*\app\$ver\launcher.exe") { return $true } }; $false } 40) -and ((Pythons).Count -eq 0)
  foreach ($q in (Pythons) + (Launchers)) { Write-Host ("after switch: " + $q.ProcessId + " " + $q.Name + " " + $q.ExecutablePath + " :: " + $q.CommandLine) }
  $r["$name.switch_backup_taken"] = @(Get-ChildItem (Join-Path $local "backup") -Filter "launcher_入れ替え前_*.db" -ErrorAction SilentlyContinue).Count -gt 0
  $r["$name.switch_shortcut_new"] = (Link-Target $lnk) -like "*\app\Start.vbs"
  return $lnk
}

# ---- 1. 日本語と空白を含むフォルダー名 (この PC のフォルダー) ----
$share1 = Join-Path $Work "共有 フォルダー\業務ツール 統合ランチャー"
$local1 = Join-Path $Work "pc1 ローカル"
Make-Share $share1
$lnk1 = Test-Variant "local" $share1 $local1
# 戻す (共有の bat)
$code = Run-Bat (Join-Path $share1 "app\この PC を元のランチャーに戻す.bat")
$r["local.back_ok"] = ($code -eq 0) -and (Wait-Until { (Pythons).Count -gt 0 } 40) -and ((Launchers).Count -eq 0)
foreach ($q in (Pythons) + (Launchers)) { Write-Host ("after back: " + $q.ProcessId + " " + $q.Name + " " + $q.ExecutablePath + " :: " + $q.CommandLine) }
$r["local.back_shortcut_restored"] = (Link-Target $lnk1) -eq (Join-Path $share1 "Start.vbs")
$r["local.back_override_removed"] = -not (Test-Path (Join-Path $local1 "app\current_local.txt"))
Kill-All $local1

# ---- 2. \\localhost\ の共有 (UNC) ----
$dir2 = Join-Path $Work "unc 本体"
Make-Share (Join-Path $dir2 "業務ツール 統合ランチャー")
New-SmbShare -Name "btltest" -Path $dir2 -FullAccess "Everyone" | Out-Null
$share2 = "\\localhost\btltest\業務ツール 統合ランチャー"
$local2 = Join-Path $Work "pc2 ローカル"
$lnk2 = Test-Variant "unc" $share2 $local2
# 共有につながらないときも、戻す設定だけはできる (この PC の中の bat)
Remove-SmbShare -Name "btltest" -Force
$code = Run-Bat (Join-Path $local2 "app\戻す\この PC を元のランチャーに戻す.bat")
$r["unc.back_offline_ok"] = $code -eq 0
$r["unc.back_offline_override_removed"] = -not (Test-Path (Join-Path $local2 "app\current_local.txt"))
$r["unc.back_offline_no_python_started"] = (Pythons).Count -eq 0
New-SmbShare -Name "btltest" -Path $dir2 -FullAccess "Everyone" | Out-Null
$r["unc.back_offline_shortcut_restored"] = (Link-Target $lnk2) -eq (Join-Path $share2 "Start.vbs")
Kill-All $local2
Remove-SmbShare -Name "btltest" -Force
Remove-Item $lnk1, $lnk2 -ErrorAction SilentlyContinue
$r | ConvertTo-Json | Set-Content -Path $Out -Encoding UTF8
$r.GetEnumerator() | ForEach-Object { Write-Output ("{0} {1}" -f ($(if ($_.Value) { "OK " } else { "NG " })), $_.Key) }
if (@($r.Values | Where-Object { -not $_ }).Count -gt 0) { exit 1 }
