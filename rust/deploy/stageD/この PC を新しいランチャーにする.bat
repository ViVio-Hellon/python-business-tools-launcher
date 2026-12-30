@echo off
rem この PC だけ、新しいランチャー (Rust 版) に入れ替えます。ほかの PC はいまのまま (Python 版) です。設定DB は入れ替えの前に自動で写しを取ります。
setlocal
set "VER="
if exist "%~dp0pilot.txt" set /p VER=<"%~dp0pilot.txt"
set "EXE="
if defined VER if exist "%~dp0%VER%\launcher.exe" set "EXE=%~dp0%VER%\launcher.exe"
rem pilot.txt が無い・版のフォルダーが無いときも、置いてある版の launcher.exe で理由を出す
if not defined EXE for /d %%D in ("%~dp0*") do if exist "%%~fD\launcher.exe" set "EXE=%%~fD\launcher.exe"
if not defined EXE goto noexe
start "" /wait "%EXE%" --switch-this-pc --home "%~dp0.." %*
exit /b %errorlevel%
:noexe
echo 新しいランチャーが、まだ置かれていません。先に「共有に置く.bat」を実行してください。
echo 何も変えていません。
if /i not "%~1"=="--quiet" pause
exit /b 2
