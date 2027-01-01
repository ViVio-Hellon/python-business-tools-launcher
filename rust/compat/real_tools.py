"""本物の業務ツール (連携契約 v1) と新しいランチャーを組み合わせて確かめる (Windows の Actions)。

ツールの「配る zip」(tool_dist.py が作ったもの) を展開したフォルダーを <tools>/<名前>/ に置いておく。ツールのリポジトリは変えない。
一時フォルダーの設定DB だけを使う。作り物の名前だけ (PC-001 / user-01)。

    python real_tools.py <launcher-cli.exe> <tools のフォルダー> <結果の JSON> modes <何番目>/<いくつに分ける>
    python real_tools.py <launcher-cli.exe> <tools のフォルダー> <結果の JSON> together

確かめること:
  modes     登録 → 起動 → もう一度押す (二重に起動しない) → 停止 → 処理中で断られる → 強制終了 (窓・ブラウザのそれぞれ。窓だけのツールは窓だけ)
            いまの Python 版ランチャーからも、起動・停止できる (ツールの launcher_check.bat / launcher_stop.bat を使う)
  together  全部を同時に起動 → 1つを止めても、ほかが動き続ける
1つでもだめなら終了コード 1。
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from contract_exe import is_contract_exe

CLI = sys.argv[1]
TOOLS = Path(sys.argv[2]).resolve()
OUT = Path(sys.argv[3]).resolve()
HERE = Path(__file__).resolve().parent

PART = sys.argv[4] if len(sys.argv) > 4 else "modes"
SHARD = sys.argv[5] if len(sys.argv) > 5 else "1/1"

LIST = [t for t in json.loads((HERE / "tool_list.json").read_text(encoding="utf-8")) if not t.get("only_rust_only")]


def exe_of(name: str) -> Path | None:
    """配るフォルダーの中の契約 v1 の EXE (同じツールの EXE が2つあるときは英数字の名前)"""
    exes = [e for e in (TOOLS / name).rglob("*.exe") if is_contract_exe(e)]
    return min(exes, key=lambda e: (len(e.parts), not e.name.isascii(), e.name)) if exes else None

work = Path(tempfile.mkdtemp(prefix="btl_real_"))
HOME, LOCAL = work / "home", work / "local"
HOME.mkdir(parents=True)
LOG: list[str] = []


def cli(*args: str, busy: bool = False, timeout: int = 400) -> dict:
    env = dict(os.environ, USERNAME="user-01", COMPUTERNAME="PC-001")
    if busy:
        env["LAUNCHER_CONTRACT_TEST_BUSY"] = "1"
    else:
        env.pop("LAUNCHER_CONTRACT_TEST_BUSY", None)
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        try:
            p = subprocess.run([CLI, "--home", str(HOME), "--local", str(LOCAL), *args], stdin=subprocess.DEVNULL,
                               stdout=out, stderr=err, env=env, timeout=timeout)
            code = p.returncode
        except subprocess.TimeoutExpired:
            return {"error": "timeout"}
        out.seek(0)
        err.seek(0)
        text = out.read().decode("utf-8", "replace").strip()
        problem = err.read().decode("utf-8", "replace").strip()
    LOG.append(f"{' '.join(args)} -> {text[-300:]} {problem[-300:]}")
    try:
        return json.loads(text.splitlines()[-1])
    except (IndexError, ValueError):
        return {"error": problem or text, "code": code}


def status(app_id: str) -> dict:
    return cli("status", app_id)


def wait_status(app_id: str, code: int, seconds: float = 30) -> bool:
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if status(app_id).get("code") == code:
            return True
        time.sleep(1)
    return False


def run_mode(name: str, label: str, app_id: str, exe: Path, mode: str) -> dict:
    r: dict = {}
    reg = cli("register", app_id, label, str(exe), "--contract", "1", "--mode", mode)
    r["register"] = reg.get("registered") == app_id
    s1 = cli("start", app_id, "--timeout", "90")
    r["start"] = bool(s1.get("ok"))
    if mode == "browser":
        r["url_local"] = str(s1.get("url", "")).startswith("http://127.0.0.1:")
    s2 = cli("start", app_id, "--timeout", "90")
    r["again_same"] = bool(s2.get("ok")) and bool(s2.get("adopted")) and s2.get("pid") == s1.get("pid")
    st = cli("stop", app_id)
    r["stop"] = bool(st.get("stopped")) and wait_status(app_id, 1)
    # 処理中 (試験のときだけ: LAUNCHER_CONTRACT_TEST_BUSY=1) → 断られる → 強制終了
    LOG.append(f"==== busy {app_id} {mode}")
    s3 = cli("start", app_id, "--timeout", "90", busy=True)
    busy_stop = cli("stop", app_id)
    st_code = status(app_id).get("code")
    # 断られたあとも動いている (0 = 使える・2 = 準備中のどちらも「動いている」)
    r["busy_refused"] = bool(s3.get("ok")) and bool(busy_stop.get("refused")) and st_code in (0, 2)
    # ツール側の確かめ: ready の直後の --status が「準備中」(2) なら、ready が早すぎる
    r["status_after_ready"] = st_code
    r["busy_reason"] = busy_stop.get("message", "")
    forced = cli("stop", app_id, "--force")
    r["force"] = bool(forced.get("stopped")) and wait_status(app_id, 1)
    if not r["force"]:
        cli("stop", app_id, "--force")
    return r


def python_launcher(name: str, label: str, app_id: str, exe: Path) -> dict:
    """いまの Python 版ランチャー: exe を起動ファイルとして登録し、ツールの入口 (bat) で確かめて止める"""
    out = work / f"py_{name}.json"
    code = subprocess.run([sys.executable, str(HERE / "python_real_tool.py"), str(work / f"py_{name}"), str(exe), app_id, label, str(out)],
                          timeout=600, env=dict(os.environ, PYTHONIOENCODING="utf-8")).returncode
    try:
        return json.loads(out.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {"error": f"python side exit {code}"}


def problems(result: dict) -> list[str]:
    bad = []
    for name, modes in result["tools"].items():
        if "error" in modes:
            bad.append(f"{name}: {modes['error']}")
            continue
        for mode, v in modes.items():
            bad += [f"{name} {mode}: {k}" for k in ("register", "start", "again_same", "stop", "busy_refused", "force", "url_local") if k in v and not v[k]]
    for name, py in result["python"].items():
        bad += [f"{name}: Python 版から {k}" for k in ("start", "stop") if not py.get(k)]
    t = result["together"]
    bad += [f"同時: {k}" for k in ("all_started", "stopped_one", "others_alive") if t and not t.get(k)]
    return bad


def main() -> int:
    result: dict = {"tools": {}, "together": {}, "python": {}}
    n, of = (int(x) for x in SHARD.split("/"))
    mine = LIST if PART == "together" else [t for i, t in enumerate(LIST) if i % of == n - 1]
    present = []
    for t in mine:
        name, label, app_id = t["name"], t["label"], t["app_id"]
        exe = exe_of(name)
        if exe is None:
            result["tools"][name] = {"error": "契約 v1 の exe がありません"}
            continue
        present.append((name, label, app_id, exe))
        if PART == "together":
            continue
        modes = ("desktop",) if t["desktop_only"] else ("desktop", "browser")
        result["tools"][name] = {mode: run_mode(name, label, app_id, exe, mode) for mode in modes}
        print(name, json.dumps(result["tools"][name], ensure_ascii=False), flush=True)
        result["python"][name] = python_launcher(name, label, app_id, exe)
        print("python", name, json.dumps(result["python"][name], ensure_ascii=False), flush=True)
    if PART == "together":
        together(result, present)
    result["log"] = LOG
    OUT.write_text(json.dumps(result, ensure_ascii=False, indent=1), encoding="utf-8")
    bad = problems(result)
    print("\n".join(["", "だめだったこと:"] + bad) if bad else "\nすべて合格")
    return 1 if bad else 0


def together(result: dict, present: list) -> None:
    """全部を同時に起動 (窓の版) → 1つを止める → ほかは動いたまま"""
    for name, label, app_id, exe in present:
        cli("register", app_id, label, str(exe), "--contract", "1", "--mode", "desktop")
    LOG.append("==== together")
    started = {app_id: bool(cli("start", app_id, "--timeout", "120").get("ok")) for _, _, app_id, _ in present}
    time.sleep(10)
    t = result["together"]
    t["alive_before_stop"] = {app_id: status(app_id).get("code") in (0, 2) for _, _, app_id, _ in present}
    t["all_started"] = all(started.values()) and len(started) == len(LIST)
    t["started"] = started
    if present:
        first = present[0][2]
        cli("stop", first, "--force")
        t["stopped_one"] = wait_status(first, 1)
        # 動いている = 使える (0) か準備中 (2)
        t["others"] = {app_id: status(app_id).get("code") in (0, 2) for _, _, app_id, _ in present[1:]}
        t["others_alive"] = all(t["others"].values())
    for _, _, app_id, _ in present:
        cli("stop", app_id, "--force")


if __name__ == "__main__":
    sys.exit(main())
