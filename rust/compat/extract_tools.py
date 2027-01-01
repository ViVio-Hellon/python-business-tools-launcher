"""配る zip を <置く所>/<名前>/ に展開する (real_tools.py 用)。python extract_tools.py <zip と JSON の置き場> <置く所>"""
import json
import sys
import zipfile
from pathlib import Path

src, out = Path(sys.argv[1]), Path(sys.argv[2])
for p in sorted(src.glob("*.json")):
    i = json.loads(p.read_text(encoding="utf-8"))
    zipfile.ZipFile(src / i["zip"]).extractall(out / i["name"])
    print(f"{i['name']}: 版 {i['version']} {i['commit']} ({i['files']} 個)")
