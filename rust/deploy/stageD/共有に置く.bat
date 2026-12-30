@echo off
rem 新しいランチャーを、共有のランチャーのフォルダーの app の中に置きます (いまの Start.vbs・マスタ・設定DB は変えません)。
rem 置き場所は自動で見つけ、置く前に「ここに置いてよいですか?」と聞きます。
if not exist "%~dp0launcher.exe" (
  echo zip の中の launcher.exe がありません。zip をもう一度、全部展開してください。
  if /i not "%~1"=="--quiet" pause
  exit /b 2
)
start "" /wait "%~dp0launcher.exe" --place-on-share --from "%~dp0." %*
exit /b %errorlevel%
