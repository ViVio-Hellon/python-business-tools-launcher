"""C5: 画面の操作の結果を、いまの Python 版と Rust 版で比べる。どちらかが「いいえ」の項目があれば失敗。
    python compare_ui.py <Python 版の JSON> <Rust 版の JSON>
"""
import json
import sys

py = json.load(open(sys.argv[1], encoding="utf-8-sig"))
rs = json.load(open(sys.argv[2], encoding="utf-8-sig"))
names = {"start_ok": "起動", "second_click_same_pid": "もう一度押す (二重に起動しない)", "stop_asked": "停止の前に確かめる",
         "stop_ok": "停止", "busy_refused": "処理中で断られる", "force_ok": "強制終了", "sections_ok": "設定の5つの見出し",
         "save_ok": "保存 (この端末のモード)", "quit_ok": "終了"}
bad = 0
for key, label in names.items():
    a, b = bool(py.get(key)), bool(rs.get(key))
    ok = a and b
    bad += not ok
    print(f"{'合格' if ok else '違う'}  {label}: Python={a} Rust={b}")
for key in ("trial_lock_released", "real_lock_released", "save_closed"):
    print(f"{'合格' if rs.get(key) else '違う'}  (Rust だけ) {key}: {rs.get(key)}")
    bad += not rs.get(key)
print(json.dumps({"total": len(names) + 3, "bad": bad}))
sys.exit(1 if bad else 0)
