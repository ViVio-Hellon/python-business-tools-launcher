"""「現場用の一式」を、後日の現場と同じ順で、本物のツール全部で通す (Windows の Actions)。試験用の共有・設定DB だけを使う。

    python kit_e2e.py <一式を展開したフォルダー> <zip の一覧 (JSON) のフォルダー> <launcher-cli.exe> <前の版のツールのフォルダー> <作業フォルダー> <結果の JSON>

共有に置く → この PC を新しいランチャーにする → ツールを1つずつ入れ替える (起動 → 停止) → 全部を同時に起動・停止 → ランチャーの起動し直し
→ ほかの PC は変わらない → 全部の PC に広げる → 取り消す → 1つずつ元に戻す (前の版を起動 → 停止)
"""
from __future__ import annotations

import json
import shutil
import subprocess
import sys
import time
from pathlib import Path

from cdp import Browser
from screen_lib import free_port, open_port
from screen_view import problems
from swap_lib import BACK, NEW_LAUNCHER, OLD_LAUNCHER, PC, REPO, SPREAD, UNSPREAD, Result, file_hash, make_master, make_share, tree

KIT, INFO, CLI, OLD, WORK, OUT = (Path(a).resolve() for a in sys.argv[1:7])
LIST = json.loads((Path(__file__).resolve().parent / "tool_list.json").read_text(encoding="utf-8"))


def screen(pc: PC, tool: str) -> Browser:
    """窓の中を見る口を、次に起動する EXE に開ける"""
    exe = Path(pc.rows()[tool]["start_command"])
    port = free_port()
    open_port(exe, port)
    return Browser(port)


def start_stop(p: PC, tool: str, t: dict | None = None) -> tuple:
    """起動 → 起動直後の処理が終わるのを待つ → 止める。止められなければ、あとの試験の邪魔をしないように片付ける (結果は失敗のまま)"""
    b = screen(p, tool) if t else None
    st = p.call("start", tool, "--timeout", "120")
    if not (st.get("ok") or st.get("still_running")):
        return (st, {}, 0, ["起動しない"]) if t else (st, {}, 0)
    bad = []
    if b:
        bad = problems(b, None, t) if b.wait(20) else ["窓の中を見られない"]
    wait = p.idle(tool)
    st2 = p.call("stop", tool)
    if st2.get("refused") and st.get("contract") == "legacy":
        # 前の版には「止めてよいか」を聞く口が無い。起動直後の処理中で断られたら、終わるのを待ってもう一度 (利用者と同じ)
        print("   処理中で断られた:", st2.get("message", "")[:200], flush=True)
        t0 = time.monotonic()
        while st2.get("refused") and time.monotonic() - t0 < 90:
            time.sleep(5)
            st2 = p.call("stop", tool)
        wait += time.monotonic() - t0
    if not st2.get("stopped"):
        print("   片付け:", p.call("stop", tool, "--force"), flush=True)
    return (st, st2, wait, bad) if t else (st, st2, wait)


def main() -> int:
    r = Result(OUT)
    zips = [json.loads(p.read_text(encoding="utf-8")) for p in sorted(INFO.glob("*.json"))]
    want = [t for t in LIST if any(z["name"] == t["name"] for z in zips)]
    base = WORK / "共有 フォルダー"
    share = base / "業務ツール 統合ランチャー"
    make_share(share)
    tools_dir = base / "いまの 道具"
    shutil.move(str(OLD), str(tools_dir))
    master = WORK / "マスタ 置き場" / "ツール管理マスタ.sqlite3"
    start = {t["name"]: next((p for p in (tools_dir / t["name"] / n for n in ("Start.vbs", "start.bat")) if p.is_file()), None) for t in want}
    r.ok("前の版の起動ファイルが全部ある", all(start.values()), str(start))
    make_master(share, master, [{"name": t["label"], "start": str(start[t["name"]]), "port": t.get("old_port")} for t in want])
    p1, p2 = (PC(share, WORK / f"pc{i} ローカル", f"PC-00{i}", CLI, KIT) for i in (1, 2))
    for p in (p1, p2):
        p.python_sync(master)
    before, before2 = p1.old_rows(), p2.old_rows()
    master0 = file_hash(master)
    # 前の版のフォルダーの印 (動かす前に取る)
    hashes = {t["name"]: tree(tools_dir / t["name"]) for t in want}
    row_id = {}
    for t in want:
        ids = [k for k, v in before.items() if v["start_command"] == str(start[t["name"]])]
        row_id[t["name"]] = ids[0] if ids else ""
        r.ok(f"{t['label']}: 前の版が登録されている", bool(ids) and ids[0] == t.get("old_id", t["app_id"]), str(ids))
    code, _ = p1.bat("共有に置く.bat", "--home", f'"{share}"', folder=KIT)
    r.ok("共有に置く", code == 0)
    code, _ = p1.bat(NEW_LAUNCHER)
    r.ok("この PC を新しいランチャーにする", code == 0 and p1.launcher_running())

    done = []   # (row_id, 名前) 入れ替えた順
    for z in sorted(zips, key=lambda z: (z["kind"] != "main", z["name"])):
        t = next(t for t in want if t["name"] == z["name"])
        name, rid = f"{t['label']}{' (Python なし)' if z['kind'] == 'rust-only' else ''}", row_id[t["name"]]
        was = p1.rows()
        t0 = time.monotonic()
        code, text = p1.swap(KIT / "tools" / z["zip"])
        now = p1.rows()
        r.ok(f"{name}: 入れ替える", code == 0 and now[rid]["contract"] == "1", text)
        r.ok(f"{name}: ほかのツールの行は変わらない", {k: v for k, v in now.items() if k != rid} == {k: v for k, v in was.items() if k != rid})
        if code != 0:
            continue
        done.append((rid, name))
        st, st2, wait, bad = start_stop(p1, rid, t)
        r.ok(f"{name}: ランチャーから起動した窓に、そのツールの画面が出ている", not bad, str(bad))
        r.ok(f"{name}: 起動・停止", st.get("ok") and st2.get("stopped"), f"{st} {st2}")
        print(f"   ({time.monotonic() - t0:.0f}秒。起動してから止められるまで {wait:.0f}秒)", flush=True)
    for t in want:
        r.ok(f"{t['label']}: 前の版のフォルダーは変わらない", tree(tools_dir / t["name"]) == hashes[t["name"]])
    r.ok("共有のマスタは変わらない", file_hash(master) == master0)
    # ---- 全部のツールを入れた状態で
    ids = list(dict.fromkeys(i for i, _ in done))
    r.ok("ランチャーを起動し直しても、全部が新しい版のまま", p1.start_launcher() and all(p1.rows()[i]["contract"] == "1" for i in ids) and len(ids) == len(want))
    started = {i: p1.call("start", i, "--timeout", "150") for i in ids}
    for i in ids:
        p1.idle(i)
    r.ok("全部を同時に起動", all(s.get("ok") for s in started.values()), str({k: v for k, v in started.items() if not v.get("ok")}))
    first = ids[0]
    p1.call("stop", first)
    alive = {i: p1.call("status", i).get("code") in (0, 2) for i in ids[1:]}
    r.ok("1つを止めても、ほかは動く", all(alive.values()), str(alive))
    stopped = {i: p1.call("stop", i) for i in ids[1:]}
    r.ok("全部を止める", all(s.get("stopped") for s in stopped.values()), str({k: v for k, v in stopped.items() if not v.get("stopped")}))
    p2.python_sync(master)
    r.ok("ほかの PC は前の版のまま", p2.old_rows() == before2)
    # ---- 全部の PC に広げる → 取り消す
    code, text = 0, ""
    for i in ids:
        c, x = p1.bat(SPREAD, "--choose", i)
        code, text = code or c, text + (x if c else "")
    r.ok("全部の PC に広げる", code == 0, text)
    p2.python_sync(master)
    r.ok("いまのランチャーの PC は、広げても前の版のまま", p2.old_rows() == before2)
    code, _ = p2.bat(NEW_LAUNCHER)
    time.sleep(6)
    r.ok("新しいランチャーにした2台目は、全部が新しい版", code == 0 and all(p2.rows()[i]["contract"] == "1" for i in ids))
    bad = []
    for i in ids:
        st, st2, _ = start_stop(p2, i)
        if not (st.get("ok") and st2.get("stopped")):
            bad.append((i, st, st2))
    r.ok("2台目で、全部を起動・停止", not bad, str(bad))
    code, text = 0, ""
    for t in want:
        c, x = p1.bat(UNSPREAD, "--choose", t["app_id"])   # マスタにあるのは、新しい版のアプリID
        code, text = code or c, text + (x if c else "")
    r.ok("全部の PC で元に戻す", code == 0, text)
    r.ok("2台目も、次の起動で全部が前の版", p2.start_launcher() and p2.old_rows() == before2)
    p2.close_launcher()
    r.ok("1台目も、次の起動で全部が前の版", p1.start_launcher() and p1.old_rows() == before)
    # ---- もう一度入れ替えて、「元に戻す」で戻す → 前の版を起動・停止
    for z in (z for z in zips if z["kind"] == "main"):
        t = next(t for t in want if t["name"] == z["name"])
        rid = row_id[t["name"]]
        code, text = p1.swap(KIT / "tools" / z["zip"])
        code2, text2 = p1.bat(BACK, "--choose", rid)
        r.ok(f"{t['label']}: もう一度入れ替えて、元に戻す", code == 0 and code2 == 0 and p1.old_rows()[rid] == before[rid], text + text2)
        st, st2, _ = start_stop(p1, rid)
        r.ok(f"{t['label']}: 戻した前の版を起動・停止", st.get("ok") and st2.get("stopped"), f"{st} {st2}")
    r.ok("戻したあとの登録は、入れ替える前とまったく同じ", p1.old_rows() == before)
    code, _ = p1.bat(OLD_LAUNCHER)
    r.ok("元のランチャーに戻す", code == 0 and p1.old_rows() == before)
    p1.close_launcher()
    r.ok("いまの Start.vbs は変わらない・current.txt は無い", file_hash(share / "Start.vbs") == file_hash(REPO / "Start.vbs") and not (share / "app" / "current.txt").exists())
    return r.finish()


if __name__ == "__main__":
    sys.exit(main())
