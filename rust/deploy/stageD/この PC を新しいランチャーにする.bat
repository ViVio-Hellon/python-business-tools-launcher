@echo off
rem この PC だけ、新しいランチャー (Rust 版) に入れ替えます。ほかの PC はいまのまま (Python 版) です。
rem 設定DB は入れ替えの前に自動で写しを取ります。戻すときは「この PC を元のランチャーに戻す.bat」。
set /p VER=<"%~dp0pilot.txt"
start "" /wait "%~dp0%VER%\launcher.exe" --switch-this-pc --home "%~dp0.." %*
