@echo off
rem 新しいランチャーを、共有のランチャーのフォルダーの app の中に置きます (いまの Start.vbs・マスタ・設定DB は変えません)。
rem 置き場所は自動で見つけ、置く前に「ここに置いてよいですか?」と聞きます。
start "" /wait "%~dp0launcher.exe" --place-on-share --from "%~dp0." %*
