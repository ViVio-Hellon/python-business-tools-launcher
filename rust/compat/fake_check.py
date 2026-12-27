"""偽ツールの launcher_check.bat の中身 (C2 の比べる試験)。

/api/health に聞き、使えれば「使えます(URL)」と出して 0、準備中なら 2、動いていなければ 1。
いまのランチャーは最後の1行をそのまま出し、その中の URL を使う (連携契約 v1 §8)。

    python fake_check.py <ポート> <アプリID>
"""
import json
import sys
import urllib.request


def main() -> int:
    port, app_id = int(sys.argv[1]), sys.argv[2]
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(f"http://127.0.0.1:{port}/api/health", timeout=3) as res:
            data = json.loads(res.read().decode("utf-8"))
    except Exception:
        print("not running")
        return 1
    if data.get("app_id") != app_id:
        print("other app")
        return 1
    if not data.get("ready", True):
        print("starting")
        return 2
    print(f"ready(http://127.0.0.1:{port}/)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
