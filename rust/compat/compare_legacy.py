"""C2: いまの Python 版と Rust 版で、legacy のツールの起動・停止・引き継ぎの結果が同じか比べる。

同じ設定DB (Python 版の tool_registry で作る) ・同じ偽ツール (tests/_fake_tool.py・_stop_tool.py) を、
* Python 版: いまの ToolManager (app_manager.py) をそのまま動かす
* Rust 版:   launcher-cli (start / status / stop / adopt)
で動かし、起動できたか・止まったか・断られたか・引き継げたか・プロセスが残っていないかを比べる。

すべて一時フォルダーの中で行う (本物の設定DB・共有のマスタには触らない)。ブラウザーは開かない。

    python compare_legacy.py <launcher-cli の道>
終了コード 0 = すべての項目で両方とも「はい」、1 = 違いか、両方だめな項目があった
"""
from __future__ import annotations

import json
import os
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
import webbrowser
from pathlib import Path
from unittest import mock

REPO = Path(__file__).resolve().parents[2]
TESTS = REPO / "tests"
HERE = Path(__file__).resolve().parent
PY = sys.executable
WINDOWS = os.name == "nt"


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def write_script(path: Path, command: list[str]) -> None:
    """その OS で動く `.bat` (Windows は本物の bat、ほかはシェルスクリプト)。"""
    path.parent.mkdir(parents=True, exist_ok=True)
    if WINDOWS:
        line = " ".join(f'"{c}"' for c in command)
        path.write_text(f"@echo off\r\n{line} %*\r\nexit /b %errorlevel%\r\n", encoding="ascii", errors="replace")
    else:
        line = " ".join("'" + c.replace("'", "'\\''") + "'" for c in command)
        path.write_text(f"#!/bin/sh\n{line} \"$@\"\n", encoding="utf-8")
        path.chmod(0o755)


def make_tool(base: Path, app_id: str, *, busy=False, exit_code=None, entries=False) -> dict:
    port = free_port()
    root = base / app_id
    (root / "config").mkdir(parents=True, exist_ok=True)
    if exit_code is not None:
        write_script(root / "start.bat", [PY, "-c", f"import sys; sys.exit({exit_code})"])
    else:
        args = [PY, str(TESTS / "_fake_tool.py"), "--port", str(port), "--app-id", app_id,
                "--display-name", app_id, "--app-root", str(root)]
        if busy:
            args.append("--busy")
        write_script(root / "start.bat", args)
    stop = [PY, str(TESTS / "_stop_tool.py"), str(port)]
    if entries:
        write_script(root / "launcher_check.bat", [PY, str(HERE / "fake_check.py"), str(port), app_id])
        write_script(root / "launcher_stop.bat", stop)
    else:
        write_script(root / "stop.bat", stop)
    (root / "config" / "app.json").write_text(json.dumps({"app_id": app_id, "local_dir_name": f"Fake_{app_id}",
                                                          "server": {"port": port}}), encoding="utf-8")
    return {"app_id": app_id, "port": port, "start": str(root / "start.bat")}


def health_pid(port: int) -> int:
    try:
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with opener.open(f"http://127.0.0.1:{port}/api/health", timeout=2) as r:
            return int(json.loads(r.read()).get("pid") or 0)
    except Exception:
        return 0


def wait_port_free(port: int, seconds: float = 15) -> bool:
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if not health_pid(port):
            return True
        time.sleep(0.2)
    return False


class Env:
    def __init__(self) -> None:
        self.dir = Path(tempfile.mkdtemp(prefix="btl_compare_"))
        self.local = self.dir / "local"
        self.home = self.dir / "home"
        self.home.mkdir(parents=True)
        os.environ["BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR"] = str(self.local)
        sys.path.insert(0, str(REPO))
        from launcher import app_config
        app_config.APP_ROOT = self.home
        from launcher import browser, tool_registry
        self.registry = tool_registry
        # ブラウザーを開かない (Chromium 系を見つけない → 既定のブラウザーへ渡す、をしないようにする)
        mock.patch.object(browser, "find_browser", return_value=None).start()
        mock.patch.object(webbrowser, "open", return_value=True).start()
        tool_registry.initialize()

    def register(self, spec: dict) -> None:
        self.registry.save(self.registry.Tool(app_id=spec["app_id"], display_name=spec["app_id"],
                                              start_command=spec["start"], port=spec["port"],
                                              stop_method="auto", ui_mode="browser"))

    def manager(self):
        from app_manager import ToolManager
        return ToolManager()


def py_start(env: Env, app_id: str, timeout: float = 60) -> dict:
    from app_manager import State
    m = env.manager()
    m.select(app_id)
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        st = m.status
        if st.app_id == app_id and st.state in (State.RUNNING, State.ERROR) and app_id not in m.starting_ids:
            break
        time.sleep(0.2)
    ok = app_id in m.running
    return {"ok": ok, "manager": m}


def py_stop(m, app_id: str, force: bool = False) -> dict:
    ok = m._stop_blocking(app_id, force=force)
    return {"stopped": bool(ok), "refused": (not ok) and m.stop_refused(app_id)}


def rs(cli: str, env: Env, *args: str) -> dict:
    # 出力はパイプではなくファイルで受ける (起こしたツールにパイプが渡っても、待ち続けないように)
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        try:
            proc = subprocess.run([cli, "--home", str(env.home), "--local", str(env.local), *args],
                                  stdin=subprocess.DEVNULL, stdout=out, stderr=err, timeout=180)
            code = proc.returncode
        except subprocess.TimeoutExpired:
            return {"error": "launcher-cli が 180 秒で終わらない", "code": None}
        out.seek(0)
        err.seek(0)
        text = out.read().decode("utf-8", errors="replace")
        problem = err.read().decode("utf-8", errors="replace")
    try:
        return json.loads(text.strip().splitlines()[-1])
    except (IndexError, ValueError):
        return {"error": problem.strip() or text.strip(), "code": code}


def main(cli: str) -> int:
    env = Env()
    tools = env.dir / "tools"
    results: list[tuple[str, object, object]] = []

    def same(name: str, py_value, rs_value) -> None:
        results.append((name, py_value, rs_value))

    # 1. 起動ファイル (stop.bat のある Web のツール)
    web = make_tool(tools, "fake.web")
    env.register(web)
    p = py_start(env, "fake.web")
    py_alive = bool(health_pid(web["port"]))
    p_stop = py_stop(p["manager"], "fake.web")
    py_gone = wait_port_free(web["port"])
    r = rs(cli, env, "start", "fake.web", "--timeout", "60")
    rs_alive = bool(health_pid(web["port"]))
    r_status = rs(cli, env, "status", "fake.web")
    r_stop = rs(cli, env, "stop", "fake.web")
    rs_gone = wait_port_free(web["port"])
    same("web: 起動できた", p["ok"] and py_alive, r.get("ok") and rs_alive)
    same("web: 起動確認が ready", True, r_status.get("state") == "ready")
    same("web: 止まった", p_stop["stopped"] and py_gone, r_stop.get("stopped") and rs_gone)

    # 2. 処理中で断るツール (強制なし → 断られる、強制 → 止まる)
    busy = make_tool(tools, "fake.busy", busy=True)
    env.register(busy)
    p = py_start(env, "fake.busy")
    p1 = py_stop(p["manager"], "fake.busy")
    py_still = bool(health_pid(busy["port"]))
    p2 = py_stop(p["manager"], "fake.busy", force=True)
    py_gone = wait_port_free(busy["port"])
    rs(cli, env, "start", "fake.busy", "--timeout", "60")
    r1 = rs(cli, env, "stop", "fake.busy")
    rs_still = bool(health_pid(busy["port"]))
    r2 = rs(cli, env, "stop", "fake.busy", "--force")
    rs_gone = wait_port_free(busy["port"])
    same("busy: 強制なしは止めずに断られる", (not p1["stopped"]) and py_still, (not r1.get("stopped")) and r1.get("refused") and rs_still)
    same("busy: 強制終了で止まる", p2["stopped"] and py_gone, r2.get("stopped") and rs_gone)

    # 3. 起動ファイルがすぐ 0 以外で終わる (起動できない)
    broken = make_tool(tools, "fake.broken", exit_code=3)
    env.register(broken)
    p = py_start(env, "fake.broken", timeout=30)
    r = rs(cli, env, "start", "fake.broken", "--timeout", "30")
    same("broken: 起動できない", not p["ok"], not r.get("ok"))
    same("broken: 理由に戻り値が出る", True, "3" in str(r.get("message", "")))

    # 4. ツールの入口 (launcher_check.bat / launcher_stop.bat) のあるツール
    ent = make_tool(tools, "fake.entries", entries=True)
    env.register(ent)
    p = py_start(env, "fake.entries")
    p_stop = py_stop(p["manager"], "fake.entries")
    py_gone = wait_port_free(ent["port"])
    r = rs(cli, env, "start", "fake.entries", "--timeout", "60")
    r_status = rs(cli, env, "status", "fake.entries")
    r_stop = rs(cli, env, "stop", "fake.entries")
    rs_gone = wait_port_free(ent["port"])
    same("entries: 起動できた", p["ok"], r.get("ok"))
    same("entries: 入口の答えの URL を使う", True, r_status.get("url") == f"http://127.0.0.1:{ent['port']}/")
    same("entries: 入口で止まった", p_stop["stopped"] and py_gone, r_stop.get("stopped") and rs_gone and r_stop.get("method") == "launcher_stop.bat")

    # 5. 引き継ぎ (Python 版が起動 → Rust 版が引き継いで止める / その逆)
    p = py_start(env, "fake.web")
    r_adopt = rs(cli, env, "adopt")
    rs_found = any(a["app_id"] == "fake.web" for a in r_adopt.get("adopted", []))
    r_stop = rs(cli, env, "stop", "fake.web")
    gone1 = wait_port_free(web["port"])
    r = rs(cli, env, "start", "fake.web", "--timeout", "60")
    m = env.manager()
    adopted = m.adopt_running()
    py_found = any(x.app_id == "fake.web" for x in adopted)
    p_stop = py_stop(m, "fake.web")
    gone2 = wait_port_free(web["port"])
    same("引き継ぎ: 相手の起動したツールを見つける", py_found, rs_found)
    same("引き継ぎ: 引き継いだツールを止められる", p_stop["stopped"] and gone2, r_stop.get("stopped") and gone1)

    # 各項目は「〜できた」の形。**両方とも「はい」のときだけ合格** (両方とも失敗して「同じ」を合格にしない)
    differ = [(n, a, b) for n, a, b in results if not (bool(a) and bool(b))]
    for name, a, b in results:
        mark = "合格" if bool(a) and bool(b) else ("違う" if bool(a) != bool(b) else "両方だめ")
        print(f"{mark}  {name}: Python={bool(a)} Rust={bool(b)}")
    print(json.dumps({"total": len(results), "differ": len(differ)}, ensure_ascii=False))
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
