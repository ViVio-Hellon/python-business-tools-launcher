"""進み具合の知らせ (progress) を出すデスクトップ版の偽ツール (契約 v1 の起動待ちの試験)。

    python fake_progress.py --kind long|stall|forever [--every 秒] [--for 秒] --app-id <ID> --launcher-protocol 1
* long:    every 秒ごとに progress を for 秒出してから ready (準備に時間のかかるツール)
* stall:   progress を2回出したあと、何も出さずに動き続ける (途中で progress が止まる)
* forever: progress を出し続け、ready を出さない (上限を超える)
--status は 1、--stop は 0 (片付けのため)
"""
import argparse
import json
import os
import sys
import time


def say(event, app_id, **extra):
    print(json.dumps({"protocol": 1, "event": event, "app_id": app_id, **extra}, ensure_ascii=False), flush=True)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--kind", default="long")
    ap.add_argument("--every", type=float, default=0.5)
    ap.add_argument("--for", dest="duration", type=float, default=4.0)
    ap.add_argument("--app-id", default="fake.progress")
    ap.add_argument("--launcher-protocol", default="")
    ap.add_argument("--status", action="store_true")
    ap.add_argument("--stop", action="store_true")
    ap.add_argument("--force", action="store_true")
    ap.add_argument("--browser", action="store_true")
    a = ap.parse_args()
    if a.status:
        print('{"protocol":1,"state":"stopped"}')
        return 1
    if a.stop:
        print("止めました")
        return 0
    began = time.monotonic()
    n = 0
    while True:
        elapsed = time.monotonic() - began
        if a.kind == "long" and elapsed >= a.duration:
            say("ready", a.app_id, mode="desktop", pid=os.getpid(), version="1.0.0", reused=False)
            break
        if a.kind == "stall" and n >= 2:
            break
        n += 1
        say("progress", a.app_id, message=f"データを読み込んでいます ({n})")
        time.sleep(a.every)
    while True:
        time.sleep(1)


if __name__ == "__main__":
    sys.exit(main())
