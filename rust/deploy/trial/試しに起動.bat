@echo off
rem 業務ツール統合ランチャー Rust 版を「試し」で起動します (いまの設定DB・ツール管理マスタは読むだけで、写しで動きます)
rem 下の HOME を、いまのランチャーのフォルダー (Start.vbs のある共有フォルダー) に書き換えてください
set HOME_DIR=\\server\share\業務ツール統合ランチャー
start "" "%~dp0launcher.exe" --trial --home "%HOME_DIR%"
