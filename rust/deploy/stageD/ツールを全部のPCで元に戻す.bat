@echo off
rem 「ツールを全部のPCに広げる.bat」で広げたツールを、全部の PC で前の版に戻します (ツール管理マスタに書きます)。データは消えません。
setlocal
set "VER="
if exist "%~dp0pilot.txt" set /p VER=<"%~dp0pilot.txt"
set "EXE="
if defined VER if exist "%~dp0%VER%\launcher.exe" set "EXE=%~dp0%VER%\launcher.exe"
rem pilot.txt が無い・版のフォルダーが無いときも、置いてある版の launcher.exe で理由を出す
if not defined EXE for /d %%D in ("%~dp0*") do if exist "%%~fD\launcher.exe" set "EXE=%%~fD\launcher.exe"
if not defined EXE goto noexe
echo 戻すツールを、一覧から選んでください。この窓は閉じずに、そのままお待ちください。
start "" /wait "%EXE%" --unspread-tool --home "%~dp0.." %*
exit /b %errorlevel%
:noexe
echo 新しいランチャーが、まだ置かれていません。先に「共有に置く.bat」を実行してください。
echo 何も変えていません。
echo %* | find "--quiet" >nul || pause
exit /b 2
