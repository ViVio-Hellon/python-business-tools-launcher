@echo off
rem この PC を、いまのランチャー (Python 版) に戻します。
set /p VER=<"%~dp0pilot.txt"
start "" /wait "%~dp0%VER%\launcher.exe" --switch-back --home "%~dp0.." %*
