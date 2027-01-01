"""前の版のツールを取り出す (kit_e2e.py の「いまのツール」)。python old_tools.py <置く所>"""
import json
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)


def get(t: dict) -> None:
    d = out / t["name"]
    subprocess.run(["git", "init", "-q", str(d)], check=True)
    for cmd in (["config", "core.longpaths", "true"], ["fetch", "-q", "--depth", "1", f"https://github.com/ViVio-Hellon/{t['name']}", t["old"]], ["checkout", "-q", "FETCH_HEAD"]):
        subprocess.run(["git", "-C", str(d), *cmd], check=True)
    subprocess.run(["cmd", "/c", "rmdir", "/s", "/q", str(d / ".git")] if sys.platform == "win32" else ["rm", "-rf", str(d / ".git")], check=True)


with ThreadPoolExecutor(5) as ex:
    list(ex.map(get, json.loads((Path(__file__).resolve().parent / "tool_list.json").read_text(encoding="utf-8"))))
reqs = sorted(out.glob("*/requirements.txt"))
subprocess.run([sys.executable, "-m", "pip", "install", "-q", *[x for r in reqs for x in ("-r", str(r))]], check=True)
print("取り出した前の版:", sorted(p.name for p in out.iterdir()))
