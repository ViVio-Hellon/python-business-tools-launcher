# 段階D の一式のフォルダーを作る。1つでも欠けていたら失敗する (Actions の stageD と tools-e2e が使う)。
#   make_kit.ps1 -Out <フォルダー> [-Bin <exe のあるフォルダー>]
# BOM 付き UTF-8。
param([Parameter(Mandatory = $true)][string]$Out, [string]$Bin = "rust/target/release")
$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
New-Item -ItemType Directory -Force $Out | Out-Null
foreach ($n in "launcher.exe", "launcher-waiter.exe", "launcher-cli.exe") { Copy-Item (Join-Path $Bin $n) $Out }
Copy-Item (Join-Path $repo "rust/deploy/Start.vbs") $Out
Copy-Item (Join-Path $repo "rust/deploy/stageD/*.bat") $Out
Copy-Item (Join-Path $repo "docs/段階D_手順.md") (Join-Path $Out "手順.md")
$need = @("共有に置く.bat", "launcher.exe", "launcher-waiter.exe", "launcher-cli.exe", "Start.vbs", "手順.md",
  "この PC を新しいランチャーにする.bat", "この PC を元のランチャーに戻す.bat",
  "ツールを入れ替える.bat", "ツールを元に戻す.bat", "ツールを全部のPCに広げる.bat", "ツールを全部のPCで元に戻す.bat")
$missing = @($need | Where-Object { -not (Test-Path -LiteralPath (Join-Path $Out $_)) -or (Get-Item -LiteralPath (Join-Path $Out $_)).Length -eq 0 })
if ($missing.Count -gt 0) { throw ("一式に足りないファイル: " + ($missing -join ", ")) }
Get-ChildItem $Out | ForEach-Object { Write-Output ("{0}  {1}" -f $_.Name, $_.Length) }
