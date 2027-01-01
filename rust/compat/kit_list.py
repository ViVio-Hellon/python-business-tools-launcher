"""一式に「ツールの一覧.md」を入れ、全部そろっているかを確かめる。python kit_list.py <check の出力> <一式のフォルダー>"""
import sys
from pathlib import Path

table = Path(sys.argv[1]).read_bytes()
text = table.decode("utf-16") if table[:2] in (b"\xff\xfe", b"\xfe\xff") else table.decode("utf-8-sig")
kit = Path(sys.argv[2])
(kit / "ツールの一覧.md").write_text("# この一式に入っているツール\n\n" + text.replace("\r\n", "\n") + "\n「ツールを入れ替える.bat」に、`tools` フォルダーの zip を1つずつ重ねます。やり方は「手順.md」です。\n", encoding="utf-8")
zips = list((kit / "tools").glob("*.zip"))
rows = [line for line in text.splitlines() if ".zip" in line]
if not zips or len(zips) != len(rows):
    raise SystemExit(f"一覧と zip の数が合いません: {len(rows)} / {len(zips)}")
print(f"ツールの zip {len(zips)} 個")
