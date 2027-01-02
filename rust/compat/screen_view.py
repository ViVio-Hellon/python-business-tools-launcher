"""配る zip の中身を起動し、窓の版とブラウザ版の**画面の中身**を確かめる (Windows の Actions の tools-e2e)。

    python screen_view.py <名前> <配る zip> <画像を置く所> <結果の JSON>

起動・停止だけでは、窓に「Forbidden」と出ているだけのツールを見落とす。次を全部見る:
  * そのツールの決まった見出し・ボタン (tool_list.json の view.has) が出ている
  * 「Forbidden」「Not Found」や、真っ白な画面でない
  * 画面のボタン (view.press の [ボタン, 押したあとに出る文] の順) を本当に押すと、決まった画面に変わる
画像は、共有のサーバー名を伏せてから撮る (このリポジトリは公開)。
"""
from __future__ import annotations

import base64
import io
import json
import os
import re
import shutil
import subprocess
import sys
import time
import zipfile
from pathlib import Path

from cdp import Browser
from contract_exe import is_contract_exe
from screen_lib import WORK, Edge, Tool, end, user32, wait_window, windows
from swap_lib import Result

ERRORS = r"(?im)^\W*((\d{3}\s*)?(forbidden|not found|unauthorized|bad request|internal server error|bad gateway|service unavailable)\b|.{0,40}(このサイトにアクセスできません|このページに(到達|アクセス)できません|ページが見つかりません)|ERR_[A-Z_]+|.{0,30}(can.t be reached|refused to connect))"

# 画面に見えている文 (窓の中の小さな画面も)。ボタンは、文・名前・場所
SEE = """(() => {
  const shown = e => { const r = e.getBoundingClientRect(), c = e.ownerDocument.defaultView.getComputedStyle(e); return r.width > 1 && r.height > 1 && c.visibility !== 'hidden' && c.display !== 'none' && +c.opacity > 0; };
  const out = {text: '', url: '', buttons: [], heads: [], marks: ''}, seen = window.__seen = [];
  const walk = (d, x, y) => {
    out.text += '\\n' + (d.body ? d.body.innerText : ''); out.url += ' ' + d.location.href;
    for (const e of d.querySelectorAll('h1,h2,h3,legend,th,label')) if (shown(e)) out.heads.push(e.innerText.trim().slice(0, 40));
    for (const e of d.querySelectorAll('button,a,summary,[role=button],[role=tab],input[type=button],input[type=submit]')) {
      if (!shown(e) || e.disabled) continue;
      const r = e.getBoundingClientRect();
      seen.push(e);
      out.buttons.push({name: (e.innerText || e.value || e.title || e.getAttribute('aria-label') || '').trim().replace(/\\s+/g, ' ').slice(0, 60), id: e.id, x: x + r.left + r.width / 2, y: y + r.top + r.height / 2});
      out.marks += e.className + (e.getAttribute('aria-selected') || '') + (e.getAttribute('aria-expanded') || '') + '|';
    }
    for (const f of d.querySelectorAll('iframe')) { try { const r = f.getBoundingClientRect(); if (shown(f) && f.contentDocument) walk(f.contentDocument, x + r.left, y + r.top); } catch (e) {} }
  };
  walk(document, 0, 0); return out;
})()"""
# 見える所まで動かす (狭い窓で、並びの外にあるボタン)。押す場所がほかのものに隠れていれば偽
REACH = """(() => {
  const e = (window.__seen || [])[%d]; if (!e || !e.isConnected) return false;
  e.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'});
  window.__hit = 0; e.addEventListener('click', () => { window.__hit = 1; }, {capture: true, once: true});
  const r = e.getBoundingClientRect(), top = e.ownerDocument.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
  return !!top && (e.contains(top) || top.contains(e) && top !== e.ownerDocument.body && top !== e.ownerDocument.documentElement);
})()"""
# 共有のサーバー名・利用者のフォルダー名を伏せる
MASK = """(() => {
  const hide = s => s.replace(/\\\\\\\\[^\\\\\\s]+/g, '\\\\\\\\■■■').replace(/(^|[\\s"'「(])\\/\\/[^\\/\\s]+/g, '$1//■■■').replace(/([A-Za-z]:\\\\Users\\\\)[^\\\\\\s]+/g, '$1■■■');
  const walk = d => {
    const w = d.createTreeWalker(d.body, NodeFilter.SHOW_TEXT); let n;
    while ((n = w.nextNode())) { const s = hide(n.data); if (s !== n.data) n.data = s; }
    for (const e of d.querySelectorAll('input,textarea')) { if (e.value) { const s = hide(e.value); if (s !== e.value) e.value = s; } if (e.placeholder) e.placeholder = hide(e.placeholder); }
    for (const f of d.querySelectorAll('iframe')) { try { if (f.contentDocument) walk(f.contentDocument); } catch (e) {} }
  };
  walk(document); return 1;
})()"""


# 窓の中の小さな画面 (別のポート・別の名前のものは、親の画面からは中が見えない)
TEXT = "innerWidth > 1 && document.body ? document.body.innerText : ''"


def inner(b: Browser, page: dict, text: str) -> list:
    """窓の中の小さな画面の全部で text を動かす"""
    out = []
    with b.on(page) as s:
        def kids(t: dict):
            for c in t.get("childFrames", []):
                yield c["frame"]["id"]
                yield from kids(c)
        for f in kids(s.call("Page.getFrameTree")["frameTree"]):
            try:
                world = s.call("Page.createIsolatedWorld", frameId=f)["executionContextId"]
                out.append(s.call("Runtime.evaluate", expression=text, contextId=world, returnByValue=True)["result"].get("value"))
            except RuntimeError:   # 別のプロセスの画面 (下で見る)・切り替わりの途中
                continue
    for f in b.get("/json/list"):
        if f.get("type") == "iframe" and f.get("webSocketDebuggerUrl"):
            with b.on(f) as s:
                out.append(s.js(text))
    return out


def see(b: Browser, page: dict) -> dict:
    with b.on(page) as s:
        now = s.js(SEE)
    now["text"] += "".join("\n" + x for x in inner(b, page, TEXT) if x)
    for p in b.pages():   # そのツールが開いた別の窓
        if p["id"] != page["id"]:
            with b.on(p) as s:
                now["text"] += "\n" + (s.js(TEXT) or "")
    return now


def wrong(now: dict, t: dict) -> list[str]:
    """画面の中身のおかしい所"""
    flat = re.sub(r"\s+", "", now["text"]) + "".join(re.sub(r"\s+", "", x["name"]) for x in now["buttons"])
    bad = [f"無い: {w}" for w in t["view"]["has"] if re.sub(r"\s+", "", w) not in flat] if t.get("view") else ["見るもの (view) が決まっていない"]
    if len(flat) < 20:
        bad.append(f"ほとんど何も出ていない ({flat!r})")
    hit = re.search(ERRORS, now["text"])
    if hit:
        bad.append(f"エラーの画面: {hit.group(0).strip()!r}")
    return bad


def problems(b: Browser, page: dict, t: dict, seconds: float = 45) -> list[str]:
    """決まった画面が出るまで待つ。出なければ、おかしい所"""
    limit, bad = time.monotonic() + seconds, ["見られない"]
    while True:
        try:
            bad = wrong(see(b, b.page("", 5) if page is None else next((p for p in b.pages() if p["id"] == page["id"]), page)), t)
        except Exception as e:   # noqa: BLE001  画面の切り替わりの途中
            bad = [f"{type(e).__name__}: {str(e)[:120]}"]
        if not bad or time.monotonic() > limit:
            return bad
        time.sleep(1)


def press_one(b: Browser, page: dict, want: str, then: str) -> tuple[bool, str]:
    """決めたボタンを、本当のマウスの動きで押し、変化を見る。then は出るはずの文 (| はどれか1つ)。空なら、画面のどこかが変わること。
    隠れたタブの中身も文に数えるので、押す前から then があるときは、選ばれているタブ (ボタンの形) か場所も変わること"""
    flat = lambda s: re.sub(r"\s+", "", s)
    there = lambda now: any(flat(w) in flat(now["text"]) for w in then.split("|"))
    find = lambda now: [n for n, x in enumerate(now["buttons"]) if want == "#" + x["id"] or flat(want) == flat(x["name"])] or [n for n, x in enumerate(now["buttons"]) if flat(want) in flat(x["name"])]
    clear, limit = False, time.monotonic() + 10
    while not clear:
        was = see(b, page)
        hit = find(was)
        if not hit:
            return False, f"「{want}」が無い"
        with b.on(page) as s:
            clear = s.js(REACH % hit[0])
        if not clear:
            if time.monotonic() > limit:
                return False, f"「{want}」は、ほかのものに隠れていて押せない"
            time.sleep(0.5)
    was = see(b, page)   # 動かしたあとの場所
    hit = [was["buttons"][n] for n in find(was)]
    if not hit:
        return False, f"「{want}」が無い"
    early = bool(then) and there(was)
    for again in range(3):
        with b.on(page) as s:
            s.call("Page.enable")
            for kind in ("mouseMoved", "mousePressed", "mouseReleased"):
                s.call("Input.dispatchMouseEvent", type=kind, x=hit[0]["x"], y=hit[0]["y"], button="none" if kind == "mouseMoved" else "left", clickCount=0 if kind == "mouseMoved" else 1)
            s.listen(2)   # 画面を移るときの問い (保存していないものがある) に答える
            asked = f" (問い {s.asked} に［はい］)" if s.asked else ""
        try:
            with b.on(page) as s:
                lost = s.js("window.__hit") == 0
        except Exception:   # noqa: BLE001  押して画面が移った・閉じた
            lost = False
        if not lost:   # ボタンに届いた。ここから先で変わらなければ、ツールの問題
            break
        print(f"   「{want}」: 試験の押す動きがボタンに届かなかった ({again + 1}回目)", flush=True)
    now, limit = was, time.monotonic() + 60
    while time.monotonic() < limit:
        time.sleep(0.5)
        try:
            now = see(b, page)
        except Exception:   # noqa: BLE001  画面の切り替わりの途中
            continue
        if there(now) and (not early or (now["url"], now["marks"]) != (was["url"], was["marks"])) if then else (now["url"], now["marks"], now["text"]) != (was["url"], was["marks"], was["text"]):
            time.sleep(2)
            err = re.search(ERRORS, see(b, page)["text"])
            return not err, f"「{want}」→ " + (f"エラーの画面 {err.group(0).strip()!r}" if err else f"「{then or '画面が変わった'}」") + asked
    err = re.search(ERRORS, now["text"])
    return False, f"「{want}」を押しても「{then or '変化'}」が出ない" + (f" (エラーの画面 {err.group(0).strip()!r})" if err else "") + f" 見出し: {' / '.join(dict.fromkeys(x for x in now['heads'] if x))[:300]}"


def picture(b: Browser, page: dict, to: Path) -> None:
    with b.on(page) as s:
        s.js(MASK)
    inner(b, page, MASK)
    with b.on(page) as s:
        to.write_bytes(base64.b64decode(s.call("Page.captureScreenshot", format="png")["data"]))


def window_picture(h: int, to: Path) -> tuple[bool, str]:
    """画面に見えているとおりの窓の画像。真っ白 (1色だけ) なら偽"""
    import ctypes
    from ctypes import wintypes
    from PIL import ImageGrab
    user32.ShowWindow(h, 9)
    user32.SetWindowPos(h, -1, 0, 0, 0, 0, 0x43)   # いちばん手前・見せる
    time.sleep(1.5)
    r = wintypes.RECT()
    user32.GetWindowRect(h, ctypes.byref(r))
    im = ImageGrab.grab((max(0, r.left), max(0, r.top), r.right, r.bottom), all_screens=True).convert("RGB")
    im.save(to)
    w, hgt = im.size
    body = im.crop((w // 50, min(60, hgt // 4), w - w // 50, hgt - hgt // 50)).resize((200, 150))
    colors = sorted((n for n, _ in body.getcolors(30000)), reverse=True)
    top = colors[0] / (200 * 150)
    return len(colors) > 12 and top < 0.995, f"色 {len(colors)}・いちばん多い色 {top:.1%}"


def view(r: Result, mode: str, b: Browser, page: dict, t: dict, shots: Path, name: str) -> None:
    bad = problems(b, page, t)
    page = next((p for p in b.pages() if p["id"] == page["id"]), page)
    now = see(b, page)
    if bad:
        print("   見出し:", " / ".join(dict.fromkeys(x for x in now["heads"] if x))[:700])
        print("   ボタン:", " / ".join(f"{x['name']}#{x['id']}" for x in now["buttons"][:60]), flush=True)
    r.ok(f"{mode}: 決まった見出し・ボタンが出ている ({'・'.join(t.get('view', {}).get('has', []))})", not bad, str(bad))
    picture(b, page, shots / f"{name}_1最初.png")
    v = t.get("view", {})
    first = v.get("press", [["", ""]])[0]
    if v.get("home") and first[1] and re.sub(r"\s+", "", first[1]) in re.sub(r"\s+", "", now["text"]):
        # 前に開いていた画面を覚えているツール。はじめの画面に戻してから押す
        print("   はじめの画面に戻す:", press_one(b, page, v["home"], "")[1], flush=True)
    if v.get("close") and any(x["name"] == v["close"] for x in now["buttons"]):
        ok, note = press_one(b, page, v["close"], "")
        r.ok(f"{mode}: 最初に出る知らせを閉じられる", ok, note)
    for n, (want, then) in enumerate(v.get("press", []), 2):
        ok, note = press_one(b, page, want, then)
        r.ok(f"{mode}: 「{want}」を押すと動く", ok, note)
        print("   " + note, flush=True)
        more = [p for p in b.pages() if p["id"] != page["id"]]
        picture(b, more[0] if more else page, shots / f"{name}_{n}押したあと.png")


def file_version(exe: Path) -> str:
    return subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-Item -LiteralPath $env:VIEW_EXE).VersionInfo.FileVersion"],
                          env=dict(os.environ, VIEW_EXE=str(exe)), capture_output=True, text=True).stdout.strip()


def stop_at_once(exe: Path, mode: str, label: str) -> None:
    """準備ができた知らせの直後に止める。処理中で断るのは契約どおりなので、失敗にはせず、止まるまでの秒を記録する"""
    tool = Tool(exe, mode)
    try:
        t, first = time.monotonic(), None
        while time.monotonic() - t < 90:
            code, text = tool.stop()
            first = first or (code, text)
            if code == 0:
                break
            time.sleep(1)
        print(f"   記録 {label}: 起動直後の停止 {'すぐ止まった' if first[0] == 0 else f'断られた {first}'}・{time.monotonic() - t:.0f} 秒で{'止まった' if code == 0 else '止まらない'}・"
              f"版 {tool.ready.get('version')}・EXE の版 {file_version(exe)}", flush=True)
    except Exception as e:   # noqa: BLE001  記録だけ
        print(f"   記録 {label}: 測れない {type(e).__name__}: {e}", flush=True)
    finally:
        end(tool)


def show(shots: Path) -> None:
    """画像を小さくして、ログにも出す (落とさなくても、あとから確かめられるように)"""
    from PIL import Image
    for p in sorted(shots.glob("*.png")):
        im, mem = Image.open(p).convert("RGB"), io.BytesIO()
        im.thumbnail((900, 700))
        im.save(mem, "JPEG", quality=40)
        text = base64.b64encode(mem.getvalue()).decode()
        for i in range(0, len(text), 8000):
            print(f"PIC {p.stem} {text[i:i + 8000]}", flush=True)


def main() -> int:
    name, dist, shots, out = sys.argv[1], *(Path(a).resolve() for a in sys.argv[2:5])
    t = next(t for t in json.loads((Path(__file__).resolve().parent / "tool_list.json").read_text(encoding="utf-8")) if t["name"] == name)
    shots.mkdir(parents=True, exist_ok=True)
    r = Result(out)
    folder = WORK / "tool"
    zipfile.ZipFile(dist).extractall(folder)
    exe = min((e for e in folder.rglob("*.exe") if is_contract_exe(e)), key=lambda e: len(e.parts))
    print(dist.name, exe.name, flush=True)
    for mode in ["desktop"] + ([] if t["desktop_only"] else ["browser"]):
        label = "窓の版" if mode == "desktop" else "ブラウザ版"
        tool = Tool(exe, mode)
        if not r.ok(f"{label}: 起動", tool.ready, tool.err):
            end(tool)
            continue
        edge = None
        try:
            if mode == "browser":
                edge = Edge(tool.url, True)
                b, page = edge.b, edge.page
            else:
                w = wait_window(tool.pid, 60)
                r.ok(f"{label}: 窓が出る", w, str(windows(tool.pid)))
                b = Browser(tool.port)
                page = b.page("", 20) if b.wait(20) else None
            if not r.ok(f"{label}: 画面の中を見られる", page):
                continue
            view(r, label, b, page, t, shots, label)
            if mode == "desktop" and w:
                ok, note = window_picture(wait_window(tool.pid, 5)[0], shots / f"{label}_9窓.png")
                r.ok(f"{label}: 窓が真っ白でない", ok, note)
        except Exception as e:   # noqa: BLE001
            r.ok(f"{label}: 画面の確かめ", False, f"{type(e).__name__}: {e}")
        finally:
            if edge:
                edge.kill()
            end(tool)
        stop_at_once(exe, mode, label)
    if os.environ.get("SHOW_PICTURES") == "true" or not all(r.items.values()):
        show(shots)
    shutil.rmtree(WORK, ignore_errors=True)
    return r.finish()


if __name__ == "__main__":
    sys.exit(main())
