"""real_tools.py の結果 (いくつかに分けたもの) を1つの表にして出す (○ / ×)。

    python real_tools_table.py <結果の JSON> ...
"""
import json
import sys

r = {"tools": {}, "python": {}, "together": {}, "log": []}
for path in sys.argv[1:]:
    one = json.load(open(path, encoding="utf-8"))
    for k in ("tools", "python", "together"):
        r[k].update(one[k])
    r["log"] += one.get("log", [])
cols = ["register", "start", "again_same", "stop", "busy_refused", "force"]
head = ["登録", "起動", "もう一度", "停止", "処理中で断る", "強制終了"]
mark = lambda v: "○" if v else "×"
print("| ツール | モード | " + " | ".join(head) + " | Python 版から起動・停止 |")
print("|---|---|" + "---|" * (len(cols) + 1))
for name, modes in r["tools"].items():
    if "error" in modes:
        print(f"| {name} | - | {modes['error']} |")
        continue
    py = r["python"].get(name, {})
    for mode, v in modes.items():
        pyt = (mark(py.get("start")) + mark(py.get("stop"))) if mode == "desktop" else ""
        print(f"| {name} | {mode} | " + " | ".join(mark(v.get(c)) for c in cols) + f" | {pyt} |")
t = r.get("together", {})
print(f"\n同時に起動: {mark(t.get('all_started'))} {t.get('started')}\n1つを止めても、ほかは動く: {mark(t.get('others_alive'))} {t.get('others')}")
for name, modes in r["tools"].items():
    for mode, v in (modes.items() if isinstance(modes, dict) else []):
        if isinstance(v, dict) and v.get("busy_reason"):
            print(f"{name} {mode} 断りの文: {v['busy_reason']}")
for name, modes in r["tools"].items():
    for mode, v in (modes.items() if isinstance(modes, dict) else []):
        if isinstance(v, dict) and v.get("status_after_ready") == 2:
            print(f"ツール側: {name} {mode}: ready を出した直後の --status が「準備中」(2) を返す (ready が早い)")
for name, py in r.get("python", {}).items():
    if py.get("start_error") or py.get("stop_detail") or py.get("error"):
        print(f"Python 版 {name}: {py}")
print(f"止める前に動いていたもの: {t.get('alive_before_stop')}")
print("\n--- 記録 (処理中の試験と、同時に起動の試験)")
show = False
for line in r.get("log", []):
    if line.startswith("==== "):
        show = ("busy" in line and any(k in line for k in ("coil", "packaging", "all-tools") ) and "desktop" in line) or "together" in line
    if show:
        print(line)
