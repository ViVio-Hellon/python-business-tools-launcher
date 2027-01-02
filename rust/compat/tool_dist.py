"""本物のツールの「配る zip」を作る (Actions の tools-e2e)。ツールのリポジトリは変えず、そのツール自身の決まり (配る形) で並べる。

    python tool_dist.py matrix [kit|life|life-switching|old]   作るツールの一覧を GitHub Actions の matrix の JSON で出す
    python tool_dist.py make <名前> <ソース> <zip を置く所> [rust-only]    配るフォルダーを作り、確かめて zip にする
    python tool_dist.py check <zip の置き場> <JSON の置き場>   全部そろっているか (欠けていたら失敗)。一覧の表を出す

matrix は、いまの既定ブランチと、Python を取り除いたブランチ rust-only (あれば) の両方を出す。
"""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

from contract_exe import is_contract_exe

OWNER = "ViVio-Hellon"
LIST = json.loads((Path(__file__).resolve().parent / "tool_list.json").read_text(encoding="utf-8"))
TOOL = {t["name"]: t for t in LIST}
# 画面・印刷の部品として exe の隣に要るもの (launcher から使う入口)
ENTRIES = ("launcher_check.bat", "launcher_stop.bat")


def heads(name: str) -> str | None:
    """ブランチの一覧。読めない (非公開で、読む鍵も無い) ときは None"""
    token = os.environ.get("TOOLS_READ_TOKEN", "")
    url = f"https://{'x-access-token:' + token + '@' if token else ''}github.com/{OWNER}/{name}"
    for _ in range(3):
        p = subprocess.run(["git", "ls-remote", "--heads", url], capture_output=True, text=True, env=dict(os.environ, GIT_TERMINAL_PROMPT="0"))
        if p.returncode == 0:
            return p.stdout
        time.sleep(3)
    return None


def ci(name: str, refs: str) -> dict[str, str]:
    """{ブランチ: そのブランチの workflow ごとの最後の結果で、合格でないもの (空なら全部合格)}。公開のリポジトリだけ読める"""
    def api(path: str) -> dict:
        p = subprocess.run(["gh", "api", f"repos/{OWNER}/{name}{path}"], capture_output=True, text=True, encoding="utf-8")
        if p.returncode:
            raise SystemExit(f"{name}: Actions の結果を読めません: {p.stderr.strip()[:200]}")
        return json.loads(p.stdout)
    out = {}
    for branch in [api("")["default_branch"], *(["rust-only"] if "refs/heads/rust-only\n" in refs else [])]:
        last: dict[str, dict] = {}
        for run in api(f"/actions/runs?branch={branch}&per_page=100")["workflow_runs"]:
            # 新しい順。やり直しで取り消された回は、結果ではない
            if run["conclusion"] != "cancelled":
                last.setdefault(run["path"], run)
        # もう無い workflow (途中で試しただけのもの) の結果は数えない
        now = {w["path"] for w in api(f"/contents/.github/workflows?ref={branch}")}
        bad = [f"{r['name']} {r['conclusion'] or r['status']} ({r['head_sha'][:7]})" for r in last.values() if r["path"] in now and r["conclusion"] not in ("success", "skipped")]
        out[branch] = ", ".join(bad) if last else "結果が無い"
        # 不合格なら、どのジョブのどの手順かまで出す (報告に使う)
        for r in last.values():
            if r["path"] in now and r["conclusion"] == "failure":
                for j in api(f"/actions/runs/{r['id']}/jobs?per_page=100")["jobs"]:
                    if j["conclusion"] == "failure":
                        print(f"   {name} {branch} {r['html_url']}: {j['name']} / " + ", ".join(x["name"] for x in j["steps"] if x["conclusion"] == "failure"), file=sys.stderr)
    return out


def matrix(what: str = "kit") -> None:
    """kit: 現場用の一式に入れるもの / life: 裏・最小化・閉じるの試験 (全部) / life-switching: そのうち切り替え中の4本だけ
    / old: 前の版も EXE のツール (通し試験で「いまのツール」として動かす EXE を、その版から作る)"""
    if what == "old":
        print("old=" + json.dumps({"tool": [{k: t[k] for k in ("name", "dir", "args", "exe", "old")} for t in LIST if t.get("old_exe")]}))
        return
    out = []
    for t in LIST:
        if what == "life-switching" and not t.get("switching"):
            continue
        refs = heads(t["name"])
        state = ci(t["name"], refs or "") if "GH_TOKEN" in os.environ and refs else {}
        base = {k: t[k] for k in ("name", "dir", "args", "exe")}
        if refs is None:
            if not t.get("only_rust_only"):
                raise SystemExit(f"読めません: {t['name']}")
            # 標準出力は GITHUB_OUTPUT に入るので、知らせは標準エラーへ
            print(f"::warning::{t['label']} ({t['name']}) は非公開で読めないため、この回に入っていません", file=sys.stderr)
            continue
        for ref, bad in state.items():
            print(f"{t['name']} {ref}: " + (f"::warning::{bad}" if bad else "そのツールの Actions は全部合格"), file=sys.stderr)
        if what != "kit" and t.get("work_ref") and f"refs/heads/{t['work_ref']}\n" in refs:
            out.append(base | {"ref": t["work_ref"], "kind": "main"})
        elif not t.get("only_rust_only"):
            out.append(base | {"ref": "", "kind": "main"})
        if "refs/heads/rust-only\n" in refs and not (what == "kit" and state.get("rust-only")):
            out.append(base | {"ref": "rust-only", "kind": "rust-only"})
    print("matrix=" + json.dumps({"tool": out}))


def copy_files(src: Path, dist: Path, patterns: list[str]) -> None:
    for pat in patterns:
        found = sorted(src.glob(pat))
        if not found:
            raise SystemExit(f"配るはずのファイルがありません: {pat}")
        for f in found:
            to = dist / f.relative_to(src)
            to.parent.mkdir(parents=True, exist_ok=True)
            shutil.copytree(f, to) if f.is_dir() else shutil.copy2(f, to)


def run(*cmd: str, cwd: Path) -> None:
    print("+", *cmd, flush=True)
    subprocess.run(cmd, cwd=cwd, check=True)


def arrange(t: dict, src: Path, exe: Path, out: Path, kind: str) -> Path:
    """配るフォルダーを作り、exe のあるフォルダーを返す"""
    maker = t["maker"]
    makers = [p for p in (*src.glob("scripts/make_dist.*"), *src.glob("tools/make_exe_dist.mjs"), *src.glob("package/make.js")) if p.suffix in (".py", ".ps1", ".mjs", ".js")]
    if kind == "rust-only" and maker == "python":
        # Python を取り除いた版: 配る形を作る道具も変わっている
        names = {p.suffix: p for p in makers}
        maker = "python" if ".py" in names else "ps1" if ".ps1" in names else "node" if ".mjs" in names else "copy"
        bat = src / "scripts" / "make_dist.bat"
        if maker == "copy" and bat.is_file() and b"--make-dist" in bat.read_bytes():
            maker = "self"
    dist = out / "dist"
    if maker == "copy":
        dist.mkdir(parents=True)
        copy_files(src, dist, t.get("files") or ["Start.vbs", "*.bat", "config", "README.md"])
        shutil.copy2(exe, dist / t.get("as_name", exe.name))
    elif maker == "node":
        tools = src / "tools"
        if (tools / "package.json").is_file():
            run("npm.cmd", "install", "--no-audit", "--no-fund", cwd=tools)
        text = (tools / "make_exe_dist.mjs").read_text(encoding="utf-8")
        run("node", "tools/make_exe_dist.mjs", "--exe", str(exe), "--out", str(dist), "--force", *(["--no-settings"] if "--no-settings" in text else []), cwd=src)
    elif maker == "rne":
        run("node", "package/make.js", str(exe), str(dist), cwd=src)
    elif maker == "self":   # そのツールの EXE が、配るフォルダーを作る
        run(str(exe), "--make-dist", "--no-settings", "--out", str(dist), "--exe", str(exe), cwd=src)
    elif maker == "ps1":
        run("powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "scripts/make_dist.ps1", "-Exe", str(exe), "-Out", str(dist), cwd=src)
    else:
        text = (src / "scripts" / "make_dist.py").read_text(encoding="utf-8")
        run(sys.executable, "scripts/make_dist.py", "--exe", str(exe), "--out", str(dist), "--force", *(["--no-settings"] if "--no-settings" in text else []), cwd=src)
    exes = [e for e in sorted(dist.rglob("*.exe"), key=lambda p: len(p.parts)) if is_contract_exe(e)]
    if not exes:
        raise SystemExit("配るフォルダーに、契約 v1 の EXE がありません")
    return exes[0].parent


def version_of(exe: Path) -> str:
    v = subprocess.run(["powershell", "-NoProfile", "-Command", f"(Get-Item -LiteralPath '{exe}').VersionInfo.FileVersion"], capture_output=True, text=True).stdout.strip()
    return v or "版なし"


def too_old(t: dict, version: str) -> None:
    """使えないと分かっている版を、一式に入れない"""
    nums = lambda v: [int(x) for x in re.findall(r"\d+", v)]
    if t.get("min_version") and nums(version) < nums(t["min_version"]):
        raise SystemExit(f"{t['name']}: {version} は使わない ({t['min_version']} 以降だけ)")


def make(name: str, src: Path, zips: Path, kind: str) -> None:
    t = TOOL[name]
    exe = (src / t["exe"]).resolve()
    with tempfile.TemporaryDirectory() as tmp:
        root = arrange(t, src.resolve(), exe, Path(tmp), kind)
        missing = [n for n in ENTRIES if not (root / n).is_file()]
        if missing:
            raise SystemExit(f"{name}: 配るフォルダーに足りないファイル: {missing}")
        if kind == "rust-only" or not t["python"]:
            py = [str(p.relative_to(root)) for p in root.rglob("*") if p.suffix.lower() in (".py", ".pyw", ".pyc")]
            if py:
                raise SystemExit(f"{name}: Python を使わない版に Python のファイルが入っています: {py[:5]}")
        version = version_of(exe)
        too_old(t, version)
        zips.mkdir(parents=True, exist_ok=True)
        target = zips / f"{t['label']}_{version}{'_Pythonなし' if kind == 'rust-only' else ''}.zip"
        commit = subprocess.run(["git", "log", "-1", "--format=%h %cs"], cwd=src, capture_output=True, text=True).stdout.strip()
        with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as z:
            for p in sorted(root.rglob("*")):
                if p.is_file() and "__pycache__" not in p.parts:
                    z.write(p, f"{t['label']}/{p.relative_to(root).as_posix()}")
        count = len(zipfile.ZipFile(target).namelist())
        info = {"name": name, "label": t["label"], "app_id": t["app_id"], "version": version, "kind": kind, "commit": commit, "zip": target.name, "files": count}
        (zips / f"{name}_{kind}.json").write_text(json.dumps(info, ensure_ascii=False), encoding="utf-8")
        print(json.dumps(info, ensure_ascii=False))


def check(folder: Path, info: Path) -> None:
    infos = [json.loads(p.read_text(encoding="utf-8")) for p in sorted(info.glob("*.json"))]
    have = {(i["name"], i["kind"]) for i in infos}
    missing = [t["name"] for t in LIST if not t.get("only_rust_only") and (t["name"], "main") not in have]
    for i in infos:
        too_old(TOOL[i["name"]], i["version"])
        z = folder / i["zip"]
        if not z.is_file() or zipfile.ZipFile(z).testzip() is not None or len(zipfile.ZipFile(z).namelist()) != i["files"]:
            missing.append(i["zip"])
    if missing:
        raise SystemExit(f"そろっていないツール: {missing}")
    print("| ツール | 版 | 中身 | zip |\n|---|---|---|---|")
    for i in infos:
        t = TOOL[i["name"]]
        kind = "Python を取り除いた版" if i["kind"] == "rust-only" else "切り替えの途中の版 (Python も要る)" if t["python"] else "Python の要らない版"
        print(f"| {i['label']} | {i['version']} ({i['commit']}) | {kind} | {i['zip']} |")


if __name__ == "__main__":
    op, *a = sys.argv[1:]
    if op == "matrix":
        matrix(*a)
    elif op == "make":
        make(a[0], Path(a[1]), Path(a[2]).resolve(), a[3] if len(a) > 3 else "main")
    else:
        sys.stdout.reconfigure(encoding="utf-8")
        check(Path(a[0]), Path(a[1]))
