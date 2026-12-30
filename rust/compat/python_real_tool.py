"""いまの Python 版ランチャー (このリポジトリの launcher/ のコード) で、本物のツールを起動・停止する。
ツールの exe を起動ファイルとして登録し (画面はアプリの窓)、ツールの入口 launcher_check.bat / launcher_stop.bat で確かめて止める。

    python python_real_tool.py <一時フォルダー> <exe> <app_id> <表示名> <結果の JSON>
"""
import json
import os
import sys
import time
from pathlib import Path
from unittest import mock

work, exe, app_id, label, out = sys.argv[1:6]
os.environ["USERNAME"] = "user-01"
os.environ["COMPUTERNAME"] = "PC-001"
sys.path.insert(0, str(Path(__file__).resolve().parent))
from python_side import setup  # noqa: E402

Path(work).mkdir(parents=True, exist_ok=True)
_, _, _, reg = setup(str(Path(work) / "local"), str(Path(work) / "home"))
from launcher import browser  # noqa: E402
import webbrowser  # noqa: E402
mock.patch.object(browser, "find_browser", return_value=("", "")).start()
mock.patch.object(webbrowser, "open", return_value=True).start()
reg.initialize()
reg.save(reg.Tool(app_id=app_id, display_name=label, start_command=exe, stop_method="auto", ui_mode="app"))
from app_manager import State, ToolManager  # noqa: E402
m = ToolManager()
r = {}
m.select(app_id)
end = time.monotonic() + 180
while time.monotonic() < end:
    st = m.status
    if app_id in m.running and app_id not in st.starting_ids:
        break
    if st.state == State.ERROR and app_id not in st.starting_ids:
        r["start_error"] = st.detail
        break
    time.sleep(1)
r["start"] = app_id in m.running
r["stop"] = bool(m._stop_blocking(app_id)) if r["start"] else False
if not r["stop"] and r["start"]:
    r["stop_detail"] = m.status.detail
    m._stop_blocking(app_id, force=True)
Path(out).write_text(json.dumps(r, ensure_ascii=False), encoding="utf-8")
print(json.dumps(r, ensure_ascii=False))
