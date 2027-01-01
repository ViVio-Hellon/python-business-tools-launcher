"""ツールの入れ替えの試験の土台 (Windows の Actions): 試験用の共有・PC を作り、現場と同じ bat を実際に動かす。

* 共有 = 一時フォルダーの中の、このリポジトリの写し。PC = ローカルの領域 (BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR) と PC 名を変えたもの
* 名前は作り物だけ (PC-001 / user-01)
* 止めるのは、この試験で起動したランチャー (ロックの記録の pid) だけ
"""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
SWITCH, BACK = "ツールを入れ替える.bat", "ツールを元に戻す.bat"
SPREAD, UNSPREAD = "ツールを全部のPCに広げる.bat", "ツールを全部のPCで元に戻す.bat"
NEW_LAUNCHER, OLD_LAUNCHER = "この PC を新しいランチャーにする.bat", "この PC を元のランチャーに戻す.bat"
# 前の版のランチャーと同じ列だけ (新しいランチャーが足す列は別に見る)
ROW = ("display_name", "start_command", "start_args", "port", "stop_method", "enabled", "ui_mode")


def alive(pid: int) -> bool:
    out = subprocess.run(["tasklist", "/fi", f"PID eq {pid}", "/fo", "csv", "/nh"], capture_output=True).stdout
    return f'"{pid}"'.encode() in out


class Result:
    def __init__(self, out: Path) -> None:
        self.items: dict[str, bool] = {}
        self.out = out

    def ok(self, name: str, value, note: str = "") -> bool:
        self.items[name] = bool(value)
        print(("OK  " if value else "NG  ") + name + (f"  -- {note}" if note and not value else ""), flush=True)
        self.out.write_text(json.dumps(self.items, ensure_ascii=False, indent=1), encoding="utf-8")
        return bool(value)

    def finish(self) -> int:
        bad = [k for k, v in self.items.items() if not v]
        print(f"\n{len(self.items) - len(bad)} / {len(self.items)} 合格" + (f"\n不合格: {bad}" if bad else ""))
        return 1 if bad or not self.items else 0


def make_share(share: Path) -> None:
    shutil.copytree(REPO, share, ignore=shutil.ignore_patterns("rust", ".git", ".github", "screens", "package", "tests", "node_modules", "__pycache__", "kit", "zips", "old-tools", "dist-*"))


def tree(folder: Path) -> str:
    """フォルダーの中身の印 (名前と中身)。1つでも変われば変わる"""
    h = hashlib.sha256()
    for p in sorted(folder.rglob("*")):
        if p.is_file() and "__pycache__" not in p.parts:
            h.update(str(p.relative_to(folder)).encode("utf-8"))
            h.update(hashlib.sha256(p.read_bytes()).digest())
    return h.hexdigest()


def file_hash(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()


class PC:
    def __init__(self, share: Path, local: Path, name: str, cli: Path, kit: Path, more: dict | None = None) -> None:
        self.share, self.local, self.name, self.cli, self.kit = share, local, name, cli, kit
        self.env = dict(os.environ, BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR=str(local), USERNAME="user-01", COMPUTERNAME=name,
                        PYTHONIOENCODING="utf-8", **(more or {}))
        self.env.pop("BTL_TEST_FAIL", None)
        local.mkdir(parents=True, exist_ok=True)

    # ---- bat
    def bat(self, name: str, *args: str, folder: Path | None = None, timeout: int = 900, **env: str) -> tuple[int, str]:
        path = (folder or self.share / "app") / name
        result = self.local / "logs" / "tool_swap_result.txt"
        for f in (result, self.local / "logs" / "switch_error.txt"):
            f.unlink(missing_ok=True)
        line = f'cmd.exe /c ""{path}" --quiet {" ".join(args)}"'
        t = time.monotonic()
        code = subprocess.run(line, env=dict(self.env, **env), stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL, timeout=timeout).returncode
        text = ""
        for f in (result, self.local / "logs" / "switch_error.txt"):
            if f.is_file():
                text = f.read_text(encoding="utf-8", errors="replace")
        print(f"   [{self.name}] {name} {' '.join(Path(a.strip(chr(34))).name for a in args)} {env or ''} -> {code} ({time.monotonic() - t:.0f}秒): "
              + text.replace("\n", " / ")[:500], flush=True)
        return code, text

    def swap(self, zip_path: Path, **env: str) -> tuple[int, str]:
        return self.bat(SWITCH, f'"{zip_path}"', **env)

    # ---- launcher-cli (起動・停止。画面は開かない)
    def call(self, *args: str, timeout: int = 300, **env: str) -> dict:
        try:
            p = subprocess.run([str(self.cli), "--home", str(self.share), "--local", str(self.local), *args], env=dict(self.env, **env),
                               stdin=subprocess.DEVNULL, capture_output=True, timeout=timeout)
        except subprocess.TimeoutExpired:
            return {"error": "timeout"}
        text = p.stdout.decode("utf-8", "replace").strip()
        try:
            return json.loads(text.splitlines()[-1])
        except (IndexError, ValueError):
            return {"error": (p.stderr.decode("utf-8", "replace") or text)[-400:]}

    def idle(self, tool: str, limit: int = 90) -> float:
        """起動した直後の処理 (マスタの読込など) が終わって、止めてよくなる (--status が 0) まで待つ。かかった秒"""
        t0 = time.monotonic()
        while time.monotonic() - t0 < limit:
            if self.call("status", tool).get("code") in (0, None):
                break
            time.sleep(1)
        return time.monotonic() - t0

    # ---- 設定DB (読むだけ)
    def rows(self) -> dict[str, dict]:
        uri = "file:" + (self.local / "data" / "launcher.db").as_posix().replace("?", "%3f").replace("#", "%23") + "?mode=ro"
        con = sqlite3.connect(uri, uri=True)
        try:
            con.row_factory = sqlite3.Row
            return {r["app_id"]: dict(r) for r in con.execute("SELECT * FROM tools")}
        finally:
            con.close()

    def old_rows(self) -> dict[str, dict]:
        return {k: {c: v.get(c) for c in ROW} | {"contract": v.get("contract") or "legacy"} for k, v in self.rows().items()}

    # ---- ランチャー
    def lock_pid(self) -> int:
        try:
            return int(json.loads((self.local / "runtime" / "launcher.lock").read_text(encoding="utf-8"))["pid"])
        except (OSError, ValueError, KeyError):
            return 0

    def launcher_running(self, seconds: float = 30) -> bool:
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            pid = self.lock_pid()
            if pid and alive(pid):
                return True
            time.sleep(0.5)
        return False

    def close_launcher(self) -> None:
        pid = self.lock_pid()
        if pid and alive(pid):
            subprocess.run(["taskkill", "/pid", str(pid), "/f"], capture_output=True)
            time.sleep(1)
        (self.local / "runtime" / "launcher.lock").unlink(missing_ok=True)

    def start_launcher(self) -> bool:
        """バーのアイコンと同じ: app\\Start.vbs から起動する (マスタもここで反映される)"""
        self.close_launcher()
        subprocess.Popen(["wscript.exe", str(self.share / "app" / "Start.vbs")], env=self.env)
        ok = self.launcher_running(60)
        time.sleep(4)   # マスタの反映が終わるまで
        return ok

    def python_sync(self, master: Path) -> None:
        """Python 版のランチャーの PC: マスタの反映"""
        subprocess.run([sys.executable, str(HERE / "swap_side.py"), "pc", str(self.share), str(self.local), str(master)], env=self.env, check=True,
                       stdout=subprocess.DEVNULL)


def make_master(share: Path, master: Path, tools: list[dict]) -> None:
    master.parent.mkdir(parents=True, exist_ok=True)
    lst = master.with_suffix(".tools.json")
    lst.write_text(json.dumps(tools, ensure_ascii=False), encoding="utf-8")
    subprocess.run([sys.executable, str(HERE / "swap_side.py"), "master", str(share), str(master), str(lst)],
                   env=dict(os.environ, USERNAME="user-01", COMPUTERNAME="PC-001"), check=True)


def smb(name: str, path: Path | None) -> None:
    """試験用の共有 (\\\\localhost\\name) を作る・消す"""
    cmd = f"New-SmbShare -Name '{name}' -Path '{path}' -FullAccess 'Everyone'" if path else f"Remove-SmbShare -Name '{name}' -Force"
    subprocess.run(["powershell", "-NoProfile", "-Command", cmd], check=True, stdout=subprocess.DEVNULL)
