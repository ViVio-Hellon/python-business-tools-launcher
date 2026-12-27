"""C5 前の試験用: ready を出さないデスクトップ版の偽ツール (契約 v1 §3「届かなくてもプロセスと窓で確かめる」)。

    python fake_desktop.py --window never|late [--delay 秒] [--marker 道] [--tk] [--child] --launcher-protocol 1

* 標準出力には何も出さない (ready を出さない)。そのまま動き続ける
* --window late: --delay 秒後に「窓を出す」
    - --marker があれば、その道に「窓を出したプロセスの番号」を書く (窓の無い OS の試験で、窓の代わりに見る)
    - --tk があれば、本物の窓 (tkinter) を出す (Windows で本物の窓の探し方を確かめる)
    - --child があれば、窓は子プロセスが出す (子孫の窓も数えるかを確かめる)
* --stop / --status にも答える (試験の片付けのため。--status は常に 1)
"""
import argparse
import os
import subprocess
import sys
import time


def show_window(args) -> None:
    if args.marker:
        with open(args.marker + ".tmp", "w", encoding="utf-8") as f:
            f.write(str(os.getpid()))
        os.replace(args.marker + ".tmp", args.marker)
    if args.tk:
        import tkinter
        root = tkinter.Tk()
        root.title("fake desktop tool")
        root.geometry("200x80")
        root.mainloop()
    while True:
        time.sleep(1)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--window", default="never")
    ap.add_argument("--delay", type=float, default=0)
    ap.add_argument("--marker", default="")
    ap.add_argument("--tk", action="store_true")
    ap.add_argument("--child", action="store_true")
    ap.add_argument("--as-child", action="store_true")
    ap.add_argument("--status", action="store_true")
    ap.add_argument("--stop", action="store_true")
    ap.add_argument("--force", action="store_true")
    ap.add_argument("--launcher-protocol", default="")
    ap.add_argument("--browser", action="store_true")
    args = ap.parse_args()
    if args.status:
        print('{"protocol":1,"state":"stopped"}')
        return 1
    if args.stop:
        print("動いていません")
        return 0
    if args.as_child:
        show_window(args)
    if args.window == "late":
        time.sleep(args.delay)
        if args.child:
            child_args = [sys.executable, __file__, "--as-child", "--window", "late"]
            if args.marker:
                child_args += ["--marker", args.marker]
            if args.tk:
                child_args.append("--tk")
            subprocess.Popen(child_args)
            while True:
                time.sleep(1)
        show_window(args)
    while True:
        time.sleep(1)


if __name__ == "__main__":
    sys.exit(main())
