"""C5 の試しの起動を Actions で試すための「本物の代わり」を作る (作り物のデータだけ)。

いまの Python 版のコードで、設定DB・ツール管理マスタ (PC-001 / user-01 など)・配布先フォルダを作る。
launcher.exe --trial は、これを本物とみなして写し、写しで動く。試したあとで、ここが変わっていないことを確かめる。

    python make_trial_source.py <フォルダー> [--scenario]
    --scenario: 画面の操作の試験用に、ふつうのツール (日報入力) と処理中で断るツール (在庫照会) の2つだけにする
"""
import json
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
root = Path(sys.argv[1]).resolve()
scenario = "--scenario" in sys.argv
os.environ["USERNAME"] = "user-01"
os.environ["COMPUTERNAME"] = "PC-001"
from python_side import setup  # noqa: E402
from compare_legacy import make_tool  # noqa: E402

local, home = root / "real_local", root / "real_home"
home.mkdir(parents=True, exist_ok=True)
_, distribution, tm, reg = setup(str(local), str(home))
reg.initialize()
if scenario:
    names = [("sample.daily", "日報入力", False), ("sample.stock", "在庫照会", True)]
else:
    names = [(f"sample.t{i:02d}", n, False) for i, n in enumerate(["日報入力", "在庫照会", "品質記録", "図面ビューア", "コイル計算", "包装仕様", "日報看板", "写真整理", "Excel変換",
             "ファイル一覧", "入力収集", "DBビューア", "全ライングラフ", "ラベル印刷", "生産計画", "点検表", "作業手順書"])]
tools = root / "tools"
specs = []
for i, (app_id, name, busy) in enumerate(names):
    spec = make_tool(tools, app_id, busy=busy)
    specs.append((spec, name))
    reg.save(reg.Tool(app_id=spec["app_id"], display_name=name, start_command=spec["start"], port=spec["port"], stop_method="auto", ui_mode="browser", order_no=(i + 1) * 10))
master = root / "share" / "launcher_ツール管理マスタ.sqlite3"
tm.ensure(master)
nos = [tm.save_tool(master, tm.MasterTool(0, name=n, start_command=s["start"], app_id=s["app_id"])) for s, n in specs]
tm.save_pc(master, tm.MasterPc(0, login_id="user-01", pc_name="PC-001", tool_nos=tuple(nos)))
tm.save_pc(master, tm.MasterPc(0, login_id="user-02", pc_name="PC-002", tool_nos=tuple(nos[:5])))
reg.set_pc_setting(reg.TOOL_MASTER_KEY, str(master))
reg.set_pc_setting("bar_select_over", "20")
tm.sync()
(home / "distribution").mkdir(exist_ok=True)
(home / "distribution" / "settings.json").write_text(json.dumps({"format": 1, "tools": []}), encoding="utf-8")
print(json.dumps({"local": str(local), "home": str(home), "master": str(master), "db": str(local / "data" / "launcher.db"),
                  "tools": [{"app_id": s["app_id"], "name": n, "port": s["port"]} for s, n in specs]}, ensure_ascii=False))
