"""本物のツールを起動し、窓・Edge・画面の中を見る共通の道具 (screen_life.py・screen_view.py・kit_e2e.py)"""
from __future__ import annotations

import ctypes
import json
import os
import queue
import socket
import subprocess
import tempfile
import threading
import time
from ctypes import wintypes
from pathlib import Path

from cdp import Browser
from swap_lib import Result, alive

WORK = Path(tempfile.mkdtemp(prefix="screen_"))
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
