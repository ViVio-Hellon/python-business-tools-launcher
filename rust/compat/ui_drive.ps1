# C5: Rust 版ランチャーの画面を、本物のボタン操作 (UI オートメーションで場所を探し、マウスで押す) で動かす。
# 手順は rust/compat/python_ui_scenario.py (いまの Python 版) と同じ。結果を JSON に書き、押す前と後の画面を写す。
#   powershell -File ui_drive.ps1 -Exe <launcher.exe> -Local <本物の代わりの local> -Home <本物の代わりの home>
#                                 -Trial <試しのフォルダー> -Out <結果の JSON> -Shots <画像のフォルダー> -Tools <ツールの JSON>
# Windows PowerShell 5.1 で動く (BOM 付き UTF-8)。
param([string]$Exe, [string]$Local, [string]$HomeDir, [string]$Trial, [string]$Out, [string]$Shots, [string]$ToolsFile)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Mouse {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, IntPtr e);
  public static void Click(int x, int y) { SetCursorPos(x, y); System.Threading.Thread.Sleep(80); mouse_event(2, 0, 0, 0, IntPtr.Zero); mouse_event(4, 0, 0, 0, IntPtr.Zero); }
}
"@
$A = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
New-Item -ItemType Directory -Force $Shots | Out-Null
$script:n = 0
function Shot($name) {
  $script:n++
  $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($b.Left, $b.Top, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path $Shots ("{0:D2}_{1}.png" -f $script:n, $name)), [System.Drawing.Imaging.ImageFormat]::Png)
}
function Windows-Like($text) {
  $all = $A::RootElement.FindAll($TS::Children, [System.Windows.Automation.Condition]::TrueCondition)
  return @($all | Where-Object { $_.Current.Name -like "*$text*" })
}
function Wait-Window($text, $seconds = 20) {
  $end = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $end) { $w = Windows-Like $text; if ($w.Count -gt 0) { return $w[0] }; Start-Sleep -Milliseconds 300 }
  return $null
}
function Find-In($win, $name) {
  $c = New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, $name)
  return $win.FindFirst($TS::Descendants, $c)
}
function Find-Edit($win, $name) {
  $c = New-Object System.Windows.Automation.AndCondition(
    (New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, $name)),
    (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, [System.Windows.Automation.ControlType]::Edit)))
  return $win.FindFirst($TS::Descendants, $c)
}
function Type-Into($win, $name, $text) {
  $e = $null; $end = (Get-Date).AddSeconds(10)
  while (-not $e -and (Get-Date) -lt $end) { $e = Find-Edit $win $name; Start-Sleep -Milliseconds 300 }
  if (-not $e) { throw "入力欄が見つかりません: $name" }
  $r = $e.Current.BoundingRectangle
  [Mouse]::Click([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2))
  Start-Sleep -Milliseconds 300
  [System.Windows.Forms.SendKeys]::SendWait("^a{DEL}$text")
  Start-Sleep -Milliseconds 500
  $vp = $null
  if ($e.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$vp)) {
    if ($vp.Current.Value -ne $text) { $vp.SetValue($text) }
  }
}
function Wait-In($win, $name, $seconds = 15) {
  $end = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $end) { $e = Find-In $win $name; if ($e) { return $e }; Start-Sleep -Milliseconds 300 }
  return $null
}
function Press($win, $name) {
  $e = Wait-In $win $name
  if (-not $e) { throw "ボタンが見つかりません: $name" }
  $r = $e.Current.BoundingRectangle
  if ($r.Width -gt 0) { [Mouse]::Click([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2)) }
  else { $e.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() }
  Start-Sleep -Milliseconds 600
}
function Health51($port) {
  try { $c = New-Object System.Net.WebClient; $c.Proxy = $null; return ($c.DownloadString("http://127.0.0.1:$port/api/health") | ConvertFrom-Json).pid } catch { return 0 }
}
function Until($block, $seconds = 60) {
  $end = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $end) { if (& $block) { return $true }; Start-Sleep -Milliseconds 400 }
  return $false
}
$tools = [IO.File]::ReadAllText($ToolsFile, [Text.Encoding]::UTF8) | ConvertFrom-Json
$daily = $tools[0]; $stock = $tools[1]
$r = [ordered]@{}
$env:BTL_TRIAL_NO_RESTART = "1"
$p = Start-Process -FilePath $Exe -ArgumentList @("--trial", "--local", "`"$Local`"", "--home", "`"$HomeDir`"", "--trial-dir", "`"$Trial`"") -PassThru
$bar = Wait-Window "業務ツール統合ランチャー" 30
if (-not $bar) { throw "バーが出ません" }
Start-Sleep -Seconds 3
Shot "bar_before_start"
# 1. 起動
Press $bar $daily.name
$r.start_ok = Until { (Health51 $daily.port) -ne 0 } 60
Start-Sleep -Seconds 2
Shot "bar_after_start"
$pid1 = Health51 $daily.port
$browsers1 = @(Get-Content $env:BTL_FAKE_BROWSER_LOG -ErrorAction SilentlyContinue).Count
# 2. もう一度押す (前に出す・二重に起動しない)
Press $bar ("● " + $daily.name)
Start-Sleep -Seconds 3
Shot "bar_after_second_click"
$r.second_click_same_pid = ($pid1 -ne 0) -and ((Health51 $daily.port) -eq $pid1) -and (@(Get-Content $env:BTL_FAKE_BROWSER_LOG -ErrorAction SilentlyContinue).Count -eq $browsers1)
# 3. ツール停止 (確かめて「はい」)
Press $bar "ツール停止"
$dlg = Wait-Window "業務ツール統合ランチャー" 10
$ask = $null; foreach ($w in (Windows-Like "業務ツール統合ランチャー")) { if (Find-In $w "はい") { $ask = $w } }
$r.stop_asked = $null -ne $ask
Shot "stop_confirm"
if ($ask) { Press $ask "はい" }
$r.stop_ok = Until { (Health51 $daily.port) -eq 0 } 60
Shot "after_stop"
# 4. 処理中で断られる → 強制終了
Press $bar $stock.name
Until { (Health51 $stock.port) -ne 0 } 60 | Out-Null
Start-Sleep -Seconds 2
Press $bar "ツール停止"
Start-Sleep -Seconds 1
foreach ($w in (Windows-Like "業務ツール統合ランチャー")) { if (Find-In $w "はい") { Press $w "はい" } }
$refused = $null
$end = (Get-Date).AddSeconds(60)
while (-not $refused -and (Get-Date) -lt $end) { foreach ($w in (Windows-Like "業務ツール統合ランチャー")) { if (Find-In $w "強制終了") { $refused = $w } }; Start-Sleep -Milliseconds 400 }
$r.busy_refused = ($null -ne $refused) -and ((Health51 $stock.port) -ne 0)
Shot "busy_refused"
if ($refused) { Press $refused "強制終了" }
$r.force_ok = Until { (Health51 $stock.port) -eq 0 } 60
Shot "after_force"
# 5. 設定: パスワード → 5つの見出し → この端末のモードを変えて保存
Press $bar "設定"
$pw = Wait-Window "管理者パスワード" 15
if (-not $pw) { throw "パスワードの窓が出ません" }
Shot "password"
$field = Wait-In $pw "管理者パスワード"
$fr = $field.Current.BoundingRectangle
if ($fr.Width -gt 0) { [Mouse]::Click([int]($fr.X + $fr.Width / 2), [int]($fr.Y + $fr.Height / 2)) }
[System.Windows.Forms.SendKeys]::SendWait("nisk{ENTER}")
Start-Sleep -Seconds 2
foreach ($w in (Windows-Like "管理者パスワード")) { if (Find-In $w "あとで") { Press $w "あとで" } }
$set = Wait-Window "- 設定" 20
if (-not $set) { throw "設定画面が出ません" }
$marks = [ordered]@{ "ツール" = "＋ ツールを追加"; "PCごとの表示" = "＋ この端末"; "この端末" = "このPCのモード"; "記録・配布" = "配布先フォルダを作る"; "管理者パスワード" = "管理者パスワードを変える" }
$seen = 0
foreach ($k in $marks.Keys) {
  Press $set $k
  Start-Sleep -Milliseconds 800
  if (Wait-In $set $marks[$k] 5) { $seen++ }
  Shot ("settings_" + $seen)
}
$r.sections_ok = $seen -eq 5
Press $set "この端末"
Type-Into $set "このPCのモード" "TESTMODE"
Start-Sleep -Milliseconds 500
Shot "settings_before_save"
Press $set "保存"
$r.save_closed = Until { (Windows-Like "- 設定").Count -eq 0 } 15
Shot "after_save"
$db = Join-Path $Trial "local\data\launcher.db"
$mode_saved = python (Join-Path $PSScriptRoot "read_pc_setting.py") $db "pc_mode"
$r.save_ok = ($mode_saved.Trim() -eq "TESTMODE") -and $r.save_closed
# 6. 終了 (動いているツールが無いので、聞かずに閉じる)
Press $bar "終了"
$r.quit_ok = Until { $p.HasExited } 15
$r.trial_lock_released = -not (Test-Path (Join-Path $Trial "local\runtime\launcher.lock"))
$r.real_lock_released = -not (Test-Path (Join-Path $Local "runtime\launcher.lock"))
if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
$r | ConvertTo-Json | Set-Content -Path $Out -Encoding UTF8
$r | ConvertTo-Json
