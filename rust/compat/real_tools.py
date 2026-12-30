"""C6/段階D の準備: 本物の業務ツール (連携契約 v1) と新しいランチャーを組み合わせて確かめる (Windows の Actions)。

ツールのフォルダー (exe と launcher_check.bat などが並ぶ) を <tools>/<名前>/ に置いておく。ツールのリポジトリは変えない。
一時フォルダーの設定DB だけを使う。作り物の名前だけ (PC-001 / user-01)。

    python real_tools.py <launcher-cli.exe> <tools のフォルダー> <結果の JSON>

確かめること (デスクトップ版・ブラウザ版のそれぞれ):
  登録 → 起動 → もう一度押す (二重に起動しない) → 停止 → 処理中で断られる → 強制終了
  全部を同時に起動 → 1つを止めても、ほかが動き続ける
  いまの Python 版ランチャーからも、起動・停止できる (ツールの launcher_check.bat / launcher_stop.bat を使う)
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

CLI = sys.argv[1]
TOOLS = Path(sys.argv[2]).resolve()
OUT = Path(sys.argv[3]).resolve()
HERE = Path(__file__).resolve().parent

# 名前・アプリID・exe (ツールのフォルダーの中)
TARGETS = [
    ("all-lines-graph-analysis", "全ライングラフ", "all-lines-graph-analysis", "AllLinesGraph.exe"),
    ("actuals-dashboard", "倉入実績集計", "actuals-dashboard", "ActualsDashboard.exe"),
    ("db-viewer", "DBビューア", "nlm.db-viewer", "DBビューア.exe;DBViewer.exe"),
    ("excel-layout-csv-converter", "Excel変換", "nlm.excel-csv-converter", "ExcelCsvConverter.exe"),
    ("Coil-tools", "コイル梱包ツール", "nlm.coil-packing-tools", "CoilPackingTools.exe"),
    ("python-web-tools", "梱包材ツール", "nlm.packaging-tool", "PackagingTool.exe"),
    ("all-tools", "日報複合ツール", "nlm.all-tools", "AllTools.exe"),
]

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


def main() -> int:
    result: dict = {"tools": {}, "together": {}, "python": {}}
    present = []
    for name, label, app_id, exe_name in TARGETS:
        exe = next((TOOLS / name / n for n in exe_name.split(";") if (TOOLS / name / n).is_file()), TOOLS / name / exe_name.split(";")[0])
        if not exe.is_file():
            result["tools"][name] = {"error": f"exe がありません: {exe}"}
            continue
        present.append((name, label, app_id, exe))
        result["tools"][name] = {mode: run_mode(name, label, app_id, exe, mode) for mode in ("desktop", "browser")}
        print(name, json.dumps(result["tools"][name], ensure_ascii=False), flush=True)
    # 全部を同時に起動 (デスクトップ版) → 1つを止める → ほかは動いたまま
    for name, label, app_id, exe in present:
        cli("register", app_id, label, str(exe), "--contract", "1", "--mode", "desktop")
    LOG.append("==== together")
    started = {app_id: bool(cli("start", app_id, "--timeout", "120").get("ok")) for _, _, app_id, _ in present}
    time.sleep(10)
    result["together"]["alive_before_stop"] = {app_id: status(app_id).get("code") in (0, 2) for _, _, app_id, _ in present}
    result["together"]["all_started"] = all(started.values()) and len(started) == len(TARGETS)
    result["together"]["started"] = started
    if present:
        first = present[0][2]
        cli("stop", first, "--force")
        result["together"]["stopped_one"] = wait_status(first, 1)
        # 動いている = 使える (0) か準備中 (2)。止めたツール以外は、止める前と同じプロセスのまま
        others = {app_id: status(app_id).get("code") in (0, 2) for _, _, app_id, _ in present[1:]}
        result["together"]["others_alive"] = all(others.values())
        result["together"]["others"] = others
    for _, _, app_id, _ in present:
        cli("stop", app_id, "--force")
    # いまの Python 版ランチャー
    for name, label, app_id, exe in present:
        result["python"][name] = python_launcher(name, label, app_id, exe)
        print("python", name, json.dumps(result["python"][name], ensure_ascii=False), flush=True)
    result["log"] = LOG
    OUT.write_text(json.dumps(result, ensure_ascii=False, indent=1), encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
