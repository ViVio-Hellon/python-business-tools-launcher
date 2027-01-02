"""「裏・最小化・閉じる」の試験: 画面を裏に回す・最小化する・閉じるで、ツールがどうなるか (連携契約 v1 §10)。Windows の Actions。

    python screen_life.py <ツールの名前> <配るフォルダーか zip> <ソース> <結果の JSON> [--minutes 5]

ブラウザ版:
  1 最小化   ランチャーと同じ窓 (--app) を最小化して5分 → 終わっていない・戻したらそのまま使える
  2 裏のタブ ふつうの Edge (何も足さない) で、別のタブを前に出して5分 + タブを止めて (合図が来ない) 4分 → 同じく
  3 閉じる   窓を × で閉じる → ツールが決めている秒で自分で終わる (長く待つツールは、ふつうに止められる)・また起動して使える
  4 裏のまま消える   裏に回したあとブラウザごと消える (閉じた知らせが来ない) → 4分たっても終わらない (裏は長く待つ)。待つ長さはソースの値で確かめる
窓の版 (全部のツール):
  5 最小化して5分 → 終わっていない・戻したらそのまま使える
待つ長さは、ツールの値のまま (変えない)。実在の名前は使わない。
"""
from __future__ import annotations

import json
import re
import shutil
import sys
import time
import zipfile
from pathlib import Path

from cdp import Browser
from contract_exe import is_contract_exe
from screen_lib import WORK, Edge, Tool, answers, end, look, press, rest, same_screen, usable, user32, wait_window, windows
from screen_view import problems
from swap_lib import Result

NAME, DIST, SRC, OUT = sys.argv[1], Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve(), Path(sys.argv[4]).resolve()
MIN = float(sys.argv[sys.argv.index("--minutes") + 1]) if "--minutes" in sys.argv else 5.0
T = next(t for t in json.loads((Path(__file__).resolve().parent / "tool_list.json").read_text(encoding="utf-8")) if t["name"] == NAME)
# ソースに書いてある「裏の画面を待つ長さ」
HIDDEN = {"12時間": r"(HIDDEN|BACK|silent_client_hold|hidden)\w*.*?(12 \* 60 \* 60|12(\.0)? \* 3600|43_?200)", "7日": r"HIDDEN\w*.*?(7(\.0)? \* 24(\.0)? \* 3600|7 \* 24 \* 60 \* 60|604_?800)",
          "なし": r"(\.hidden \|\| |if \w+\.hidden|not \w+\.hidden|\.hidden or |SILENT_SEC)"}


# ------------------------------------------------------------------ 場面
def browser_modes(r: Result, exe: Path) -> None:
    # 1 最小化
    t = Tool(exe, "browser")
    if not r.ok("ブラウザ版を起動", t.ready and t.url, t.err):
        return end(t)
    e = Edge(t.url, True)
    r.ok("画面が開く", e.page is not None)
    bad = problems(e.b, e.page, T)
    r.ok("ブラウザ版: このツールの画面が出ている", not bad, str(bad))
    time.sleep(8)
    before = look(e.b, e.page)
    with e.b.main() as m:
        w = m.call("Browser.getWindowForTarget", targetId=e.page["id"])["windowId"]
        m.call("Browser.setWindowBounds", windowId=w, bounds={"windowState": "minimized"})
    ok, note = rest(t, MIN)
    r.ok(f"ブラウザ版: 最小化して{MIN:g}分置いても終わらない", ok, note)
    with e.b.main() as m:
        m.call("Browser.setWindowBounds", windowId=w, bounds={"windowState": "normal"})
    usable(r, "ブラウザ版: 最小化から戻して、そのまま使える", e.b, t.url, before)
    # 3 閉じる (×)
    h = wait_window(e.p.pid, 10)
    with e.b.on(e.b.page(t.url, 10)) as s:
        # 保存していないものがあるツールは「このサイトを離れますか」と聞く。利用者と同じに［離れる］と答える
        s.call("Page.enable")
        user32.PostMessageW(h[0], 0x0010, 0, 0) if h else e.kill()
        s.listen(5)
        if s.asked:
            print("   閉じるときの問い:", s.asked, flush=True)
    limit = T["life"]["close_exit"]   # ツールが決めている秒 (ソース・設定の値)
    if limit <= 300:
        sec = t.gone(limit + 45)
        r.ok(f"ブラウザ版: 閉じたら、決めてある {limit} 秒ほどで自分で終わる", sec is not None and sec >= limit * 0.5, f"測った秒 {sec}")
        if sec is None:
            # 合図が届かなかっただけなら3分で終わる。それも過ぎるなら「裏にある」と数えられて、長く残る
            late = t.gone(max(0, 240 - limit - 45))
            print("   4分までに" + (f"終わった (さらに {late:.0f} 秒)" if late is not None else "終わらない: 閉じた画面を、裏にある画面と数えている"), flush=True)
            sec = late
    else:
        sec = t.gone(45)
        r.ok(f"ブラウザ版: 閉じてもすぐには終わらない (決めてある値 {limit} 秒)", sec is None, f"測った秒 {sec}")
    print(f"   閉じてから終わるまで: {sec} 秒 (決めてある値 {limit})", flush=True)
    if sec is None:
        code, why = t.stop()
        r.ok("ブラウザ版: 閉じたあとは、ふつうに止められる", code == 0 and t.gone(20) is not None, f"{code} {why}")
    e.kill()
    end(t)
    # 2 裏のタブ (ふつうの Edge)
    t = Tool(exe, "browser")
    if not r.ok("ブラウザ版: 閉じたあと、また起動できる", t.ready and t.url, t.err):
        return end(t)
    e = Edge(t.url, False)
    time.sleep(8)
    before = look(e.b, e.page)
    other = e.b.get("/json/new?about:blank", "PUT")
    e.b.get(f"/json/activate/{other['id']}")
    time.sleep(3)
    state = look(e.b, e.page)["visible"]
    r.ok("裏のタブになっている (試験の前提)", state == "hidden", state)
    ok, note = rest(t, MIN)
    r.ok(f"裏のタブで{MIN:g}分置いても終わらない", ok, note)
    with e.b.on(e.page) as s:
        s.call("Page.setWebLifecycleState", state="frozen")   # タブを休ませた形: 合図がまったく来ない
        ok, note = rest(t, MIN * 0.8)
        r.ok(f"裏のタブが休んで合図が止まっても、{MIN * 0.8:g}分では終わらない", ok, note)
        s.call("Page.setWebLifecycleState", state="active")
    e.b.get(f"/json/activate/{e.page['id']}")
    usable(r, "裏のタブを前に出して、そのまま使える", e.b, t.url, before)
    # 4 裏のまま消える
    e.b.get(f"/json/activate/{other['id']}")
    time.sleep(4)
    e.kill()
    ok, note = rest(t, MIN * 0.8)
    want = T["life"]["hidden"]
    r.ok(f"裏のまま合図が途切れても、{MIN * 0.8:g}分では終わらない (待つ長さ: {want})", ok, note)
    found = [f"{p.relative_to(SRC)}: {m.group(0)[:90]}" for p in sorted(SRC.rglob("*")) if p.suffix in (".rs", ".py") and "test" not in str(p.relative_to(SRC)).lower() and "target" not in p.parts
             for m in re.finditer(HIDDEN[want], p.read_text(encoding="utf-8", errors="ignore"))]
    r.ok(f"裏の画面を待つ長さが、ソースでも {want}", found, "見つからない")
    print("   " + " / ".join(found[:3]), flush=True)
    end(t)


def desktop_mode(r: Result, exe: Path) -> None:
    t = Tool(exe, "desktop")
    if not r.ok("窓の版を起動", t.ready, t.err):
        return end(t)
    w = wait_window(t.pid, 60)
    if not r.ok("窓の版: 窓が出る", w, str(windows(t.pid))):
        return end(t)
    time.sleep(8)
    w = wait_window(t.pid, 5) or w
    h = w[0]
    b = Browser(t.port)
    web = b.wait(5) and b.page("", 10) is not None
    bad = problems(b, b.page(), T) if web else ["見られない"]
    r.ok("窓の版: このツールの画面が出ている", not bad, str(bad))
    before = look(b, b.page()) if web else {}
    print(f"   窓: {w[1]!r} / 画面の中を見る口: {'ある' if web else 'ない'}", flush=True)
    user32.ShowWindow(h, 6)
    time.sleep(2)
    r.ok("窓の版: 最小化した (試験の前提)", user32.IsIconic(h))
    ok, note = rest(t, MIN)
    r.ok(f"窓の版: 最小化して{MIN:g}分置いても終わらない", ok, note)
    user32.ShowWindow(h, 9)
    user32.SetForegroundWindow(h)
    time.sleep(3)
    r.ok("窓の版: 戻すと窓が出て、固まっていない", user32.IsWindow(h) and user32.IsWindowVisible(h) and not user32.IsIconic(h) and answers(h))
    if web:
        now = look(b, b.page())
        kept = same_screen(before, now)
        r.ok("窓の版: 戻したら、そのまま使える", now["state"] == "complete" and now["visible"] == "visible" and now["timer"] < 3000 and kept >= 0.7 and press(b, b.page()),
             f"{ {k: v for k, v in now.items() if k != 'text'} } 残った行 {kept:.0%} 後: {now['text'][:300]}")
    else:
        r.ok("窓の版: 画面の中を確かめる口がある", False, "WebView2 の口につながらない (窓が固まっていないことだけ確かめた)")
    code, why = t.stop()
    if code == 3:
        # 戻した直後だけ断るのか、ずっと止められないのかを分ける (断った理由は必ず出す)
        print(f"   ツールの気になる所: 戻した直後の停止を断った: {why}", flush=True)
        t0 = time.monotonic()
        while code == 3 and time.monotonic() - t0 < 60:
            time.sleep(5)
            code, why = t.stop()
        print(f"   {time.monotonic() - t0:.0f}秒後: {code} {why}", flush=True)
    r.ok("窓の版: そのあと、ふつうに止められる", code == 0 and t.gone(20) is not None, f"{code} {why}")
    end(t)


def main() -> int:
    r = Result(OUT)
    folder = DIST
    if DIST.suffix == ".zip":
        folder = WORK / "tool"
        zipfile.ZipFile(DIST).extractall(folder)
    exes = [e for e in folder.rglob("*.exe") if is_contract_exe(e)]
    exe = min(exes, key=lambda e: (len(e.parts), not e.name.isascii(), e.name))
    print(f"{T['label']} ({NAME}) {exe.name}", flush=True)
    if not T["desktop_only"]:
        browser_modes(r, exe)
    desktop_mode(r, exe)
    shutil.rmtree(WORK, ignore_errors=True)
    return r.finish()


if __name__ == "__main__":
    sys.exit(main())
