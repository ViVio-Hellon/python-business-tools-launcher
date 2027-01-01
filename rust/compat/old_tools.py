"""前の版のツールを取り出す (kit_e2e.py の「いまのツール」)。python old_tools.py <置く所> <zip の一覧 (JSON) のフォルダー> <前の版の EXE のフォルダー>

取り出すのは、一式に zip のあるツールだけ (入っていないツールは、非公開で読めないことがある)
"""
import json
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

out = Path(sys.argv[1])
names = {json.loads(p.read_text(encoding="utf-8"))["name"] for p in Path(sys.argv[2]).glob("*.json")}
if not names:
    raise SystemExit("zip の一覧がありません")
exes = Path(sys.argv[3])
out.mkdir(parents=True, exist_ok=True)


def get(t: dict) -> None:
    d = out / t["name"]
    subprocess.run(["git", "init", "-q", str(d)], check=True)
    for cmd in (["config", "core.longpaths", "true"], ["fetch", "-q", "--depth", "1", f"https://github.com/ViVio-Hellon/{t['name']}", t["old"]], ["checkout", "-q", "FETCH_HEAD"]):
        subprocess.run(["git", "-C", str(d), *cmd], check=True)
    if t.get("old_exe"):
        # 前の版も EXE のツール: 起動ファイルが隣の EXE を探す。EXE はリポジトリに無いので、その版から作ったものを置く
        shutil.copy2(exes / t["name"] / Path(t["exe"]).name, d)
    subprocess.run(["cmd", "/c", "rmdir", "/s", "/q", str(d / ".git")] if sys.platform == "win32" else ["rm", "-rf", str(d / ".git")], check=True)


with ThreadPoolExecutor(5) as ex:
    list(ex.map(get, [t for t in json.loads((Path(__file__).resolve().parent / "tool_list.json").read_text(encoding="utf-8")) if t["name"] in names]))
reqs = sorted(out.glob("*/requirements.txt"))
subprocess.run([sys.executable, "-m", "pip", "install", "-q", *[x for r in reqs for x in ("-r", str(r))]], check=True)
print("取り出した前の版:", sorted(p.name for p in out.iterdir()))
