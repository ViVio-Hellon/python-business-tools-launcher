"""C4 の試験用の偽ブラウザー。Edge / Chrome の代わりに起こされ、受け取った引数を記録して待つ。

    python fake_browser.py --app=<URL> --user-data-dir=<道> ...
* 引数を JSON で <user-data-dir>/args.json に書く (試験が起動行を確かめる)
* 環境変数 FAKE_BROWSER_IGNORE_CLOSE=1 なら SIGTERM を無視する (「閉じて」に応じない画面)
* 子プロセスを1つ起こす (本物のブラウザーのレンダラーの代わり。閉じたとき子も残らないかを見る)
"""
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path


def main() -> int:
    if sys.argv[1:2] == ["--child"]:
        while True:
            time.sleep(1)
    profile = next((a.split("=", 1)[1] for a in sys.argv[1:] if a.startswith("--user-data-dir=")), "")
    if profile:
        Path(profile).mkdir(parents=True, exist_ok=True)
        child = subprocess.Popen([sys.executable, __file__, "--child"])
        (Path(profile) / "args.json").write_text(json.dumps({"args": sys.argv[1:], "pid": os.getpid(), "child": child.pid}), encoding="utf-8")
    if os.environ.get("FAKE_BROWSER_IGNORE_CLOSE") == "1" and hasattr(signal, "SIGTERM"):
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
    while True:
        time.sleep(0.5)


if __name__ == "__main__":
    sys.exit(main())
