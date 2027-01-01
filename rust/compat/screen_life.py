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

import ctypes
import json
import os
import queue
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import zipfile
from ctypes import wintypes
from pathlib import Path

from cdp import Browser
from contract_exe import is_contract_exe
from swap_lib import Result, alive

NAME, DIST, SRC, OUT = sys.argv[1], Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve(), Path(sys.argv[4]).resolve()
MIN = float(sys.argv[sys.argv.index("--minutes") + 1]) if "--minutes" in sys.argv else 5.0
T = next(t for t in json.loads((Path(__file__).resolve().parent / "tool_list.json").read_text(encoding="utf-8")) if t["name"] == NAME)
WORK = Path(tempfile.mkdtemp(prefix="life_"))
# ソースに書いてある「裏の画面を待つ長さ」
HIDDEN = {"12時間": r"(HIDDEN|BACK|silent_client_hold|hidden)\w*.*?(12 \* 60 \* 60|12(\.0)? \* 3600|43_?200)", "7日": r"HIDDEN\w*.*?(7 \* 24 \* 3600|7 \* 24 \* 60 \* 60|604_?800)",
          "なし": r"(\.hidden \|\| |if \w+\.hidden|not \w+\.hidden|\.hidden or |SILENT_SEC)"}
NO_WINDOW = 0x08000000

user32 = ctypes.windll.user32 if os.name == "nt" else None


def edge() -> str:
    for base in (os.environ.get("ProgramFiles(x86)", ""), os.environ.get("ProgramFiles", "")):
        p = Path(base) / "Microsoft" / "Edge" / "Application" / "msedge.exe"
        if base and p.is_file():
            return str(p)
    raise SystemExit("Edge がありません")


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


# ------------------------------------------------------------------ 窓
def family(pid: int) -> set[int]:
    out = subprocess.run(["powershell", "-NoProfile", "-Command", "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId) $($_.ParentProcessId)\" }"],
                         capture_output=True, text=True, creationflags=NO_WINDOW).stdout
    kids: dict[int, list[int]] = {}
    for line in out.splitlines():
        a = line.split()
        if len(a) == 2:
            kids.setdefault(int(a[1]), []).append(int(a[0]))
    got, todo = set(), [pid]
    while todo:
        x = todo.pop()
        if x not in got:
            got.add(x)
            todo += kids.get(x, [])
    return got


def windows(pid: int) -> list[tuple[int, str, int]]:
    """そのプロセス (と子) の、見えている窓: (番号, 題名, 広さ)。広い順"""
    pids, found = family(pid), []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def each(h, _):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(h, ctypes.byref(owner))
        if owner.value in pids and user32.IsWindowVisible(h) and not user32.GetWindow(h, 4):
            buf = ctypes.create_unicode_buffer(300)
            user32.GetWindowTextW(h, buf, 300)
            r = wintypes.RECT()
            user32.GetWindowRect(h, ctypes.byref(r))
            area = max(0, r.right - r.left) * max(0, r.bottom - r.top)
            if area > 10000:
                found.append((h, buf.value, area))
        return True

    user32.EnumWindows(each, 0)
    return sorted(found, key=lambda w: -w[2])


def wait_window(pid: int, seconds: float = 60):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        w = windows(pid)
        if w:
            return w[0]
        time.sleep(1)
    return None


def answers(h: int) -> bool:
    """窓が固まっていない"""
    got = ctypes.c_size_t()
    return bool(user32.SendMessageTimeoutW(h, 0, 0, 0, 2, 5000, ctypes.byref(got))) and not user32.IsHungAppWindow(h)


# ------------------------------------------------------------------ ツール
def open_port(exe: Path, port: int) -> None:
    """窓の中の画面を見る口を、この EXE にだけ開ける (Actions の PC の WebView2 のポリシー)。

    環境変数だけでは、起こし方を自分で決めているツールには効かない。試験の機械だけで使い、ツールは変えない
    """
    import winreg
    with winreg.CreateKeyEx(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments", 0, winreg.KEY_SET_VALUE) as k:
        winreg.SetValueEx(k, exe.name, 0, winreg.REG_SZ, f"--remote-debugging-port={port} --remote-allow-origins=*")


class Tool:
    def __init__(self, exe: Path, mode: str) -> None:
        self.exe, self.mode, self.ready, self.err = exe, mode, {}, ""
        self.port = free_port()
        env = dict(os.environ, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=f"--remote-debugging-port={self.port} --remote-allow-origins=*")
        if mode == "desktop":
            open_port(exe, self.port)
        args = [str(exe), *(["--browser"] if mode == "browser" else []), "--launcher-protocol", "1"]
        self.p = subprocess.Popen(args, cwd=exe.parent, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        lines: queue.Queue = queue.Queue()
        threading.Thread(target=lambda: [lines.put(x) for x in self.p.stdout], daemon=True).start()
        end = time.monotonic() + 120
        while time.monotonic() < end and not self.ready and not self.err:
            try:
                m = json.loads(lines.get(timeout=1).decode("utf-8", "replace"))
            except queue.Empty:
                if self.p.poll() is not None:
                    self.err = f"準備の前に終わった ({self.p.returncode})"
                continue
            except ValueError:
                continue
            if m.get("event") == "ready":
                self.ready = m
            elif m.get("event") == "error":
                self.err = str(m.get("message"))
        self.pid = int(self.ready.get("pid") or self.p.pid)
        self.url = self.ready.get("url", "")

    def status(self) -> int:
        try:
            return subprocess.run([str(self.exe), "--status"], cwd=self.exe.parent, capture_output=True, timeout=60).returncode
        except subprocess.TimeoutExpired:
            return -1

    def lives(self) -> bool:
        return alive(self.pid) and self.status() in (0, 2)

    def stop(self, force: bool = False) -> tuple[int, str]:
        p = subprocess.run([str(self.exe), "--stop", *(["--force"] if force else [])], cwd=self.exe.parent, capture_output=True, timeout=90)
        return p.returncode, p.stdout.decode("utf-8", "replace").strip()[:200]

    def gone(self, seconds: float) -> float | None:
        """終わるまでの秒。終わらなければ None"""
        t = time.monotonic()
        while time.monotonic() - t < seconds:
            if not alive(self.pid):
                return time.monotonic() - t
            time.sleep(1)
        return None


class Edge:
    """試験用のプロファイルの Edge。app=True はランチャーが開くのと同じ窓"""

    def __init__(self, url: str, app: bool) -> None:
        self.url, port = url, free_port()
        args = [edge(), f"--remote-debugging-port={port}", "--remote-allow-origins=*", f"--user-data-dir={WORK / f'edge{port}'}", "--no-first-run", "--no-default-browser-check"]
        if app:
            args += ["--disable-session-crashed-bubble", "--disable-background-timer-throttling", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", f"--app={url}"]
        else:
            args += [url]
        self.p = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.b = Browser(port)
        self.b.wait(60)
        self.page = self.b.page(url, 60)

    def kill(self) -> None:
        subprocess.run(["taskkill", "/pid", str(self.p.pid), "/t", "/f"], capture_output=True)


LOOK = """(async () => {
  const t0 = performance.now(); await new Promise(r => setTimeout(r, 300));
  let http = -1; try { http = (await fetch(location.href, {cache: 'no-store'})).status; } catch (e) { http = String(e); }
  return {state: document.readyState, visible: document.visibilityState, timer: Math.round(performance.now() - t0), http,
          title: document.title, text: (document.body ? document.body.innerText : '').slice(0, 6000)};
})()"""


def look(b: Browser, page: dict) -> dict:
    with b.on(page) as s:
        return s.js(LOOK)


def same_screen(before: dict, after: dict) -> float:
    """画面の文のうち、残っている行の割合 (時計などは変わってよい)"""
    a = [x.strip() for x in before.get("text", "").splitlines() if x.strip()]
    z = set(x.strip() for x in after.get("text", "").splitlines())
    return sum(x in z for x in a) / len(a) if a else 1.0


def press(b: Browser, page: dict) -> bool:
    """画面の左上の端を押して、押したことが画面に届くか"""
    with b.on(page) as s:
        s.js("window.__life = 0; addEventListener('mousedown', () => { window.__life++; }, {capture: true, once: true}); 1")
        for kind in ("mousePressed", "mouseReleased"):
            s.call("Input.dispatchMouseEvent", type=kind, x=2, y=2, button="left", clickCount=1)
        time.sleep(0.5)
        return s.js("window.__life") == 1


def usable(r: Result, name: str, b: Browser, url: str, before: dict) -> None:
    try:
        page = b.page(url, 20)
        time.sleep(3)   # 戻した直後の取り直し
        now = look(b, page)
        kept, hit = same_screen(before, now), press(b, page)
        ok = now["state"] == "complete" and now["visible"] == "visible" and now["http"] == 200 and now["timer"] < 3000 and kept >= 0.7 and hit
        note = f"{ {k: v for k, v in now.items() if k != 'text'} } 残った行 {kept:.0%} 押せた {hit}"
        if kept < 0.7:
            note += "\n   前: " + before["text"][:400].replace("\n", " | ") + "\n   後: " + now["text"][:400].replace("\n", " | ")
        r.ok(name, ok, note)
        print("   " + note.splitlines()[0], flush=True)
    except Exception as e:   # noqa: BLE001
        r.ok(name, False, f"{type(e).__name__}: {e}")


def rest(tool: Tool, minutes: float) -> tuple[bool, str]:
    """待つ。途中で終わったら、何秒で終わったか"""
    t = time.monotonic()
    while time.monotonic() - t < minutes * 60:
        if not alive(tool.pid):
            return False, f"{time.monotonic() - t:.0f} 秒で終わった"
        time.sleep(2)
    return tool.lives(), f"--status {tool.status()}"


def end(tool: Tool) -> None:
    if alive(tool.pid):
        tool.stop(True)
        if tool.gone(20) is None:
            subprocess.run(["taskkill", "/pid", str(tool.pid), "/t", "/f"], capture_output=True)


# ------------------------------------------------------------------ 場面
def browser_modes(r: Result, exe: Path) -> None:
    # 1 最小化
    t = Tool(exe, "browser")
    if not r.ok("ブラウザ版を起動", t.ready and t.url, t.err):
        return end(t)
    e = Edge(t.url, True)
    r.ok("画面が開く", e.page is not None)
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
    user32.PostMessageW(h[0], 0x0010, 0, 0) if h else e.kill()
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
