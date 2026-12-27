"""C5 の往復試験の Python 側: マスタの反映 (tool_master.sync) を、いまの Python 版のコードで行い、
結果のツール (設定DB) を JSON で出す。一時フォルダーだけを使う。

    python sync_side.py <local> <home> <master> setup     見本の設定DB・マスタ・起動ファイルを作る
    python sync_side.py <local> <home> <master> sync      反映して、ツールと pc_settings を JSON で出す
    python sync_side.py <local> <home> <master> dump      反映せずに出す
"""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from python_side import setup  # noqa: E402

FIELDS = ("app_id", "display_name", "order_no", "start_command", "start_args", "port", "stop_method", "enabled", "ui_mode")


def dump(reg):
    tools = sorted((({k: getattr(t, k) for k in FIELDS}) for t in reg.all_tools(include_disabled=True)), key=lambda d: d["app_id"])
    keys = {k: reg.get_pc_setting(k) for k in ("tool_master_hidden", "tool_master_managed")}
    print(json.dumps({"tools": tools, "settings": keys}, ensure_ascii=False))


def main() -> int:
    local, home, master, op = sys.argv[1:5]
    _, _, tm, reg = setup(local, home)
    path = Path(master)
    tools = Path(home) / "tools"
    if op == "setup":
        reg.initialize()
        for name in ("a", "b", "c", "d"):
            (tools / name / "config").mkdir(parents=True, exist_ok=True)
            (tools / name / "start.bat").write_text("@echo off\r\npython app.py %*\r\n", encoding="ascii")
            (tools / name / "config" / "app.json").write_text(json.dumps({"app_id": f"sample.{name}", "display_name": f"見本{name}", "server": {"port": 8700 + ord(name)}}), encoding="utf-8")
        # この端末にだけあるツール (マスタに無い)
        reg.save(reg.Tool(app_id="local.only", display_name="この端末だけ", start_command=str(tools / "d" / "start.bat"), port=1))
        tm.ensure(path)
        nos = [tm.save_tool(path, tm.MasterTool(0, name=f"見本{n}", start_command=str(tools / n / "start.bat"))) for n in ("a", "b", "c")]
        tm.save_tool(path, tm.MasterTool(0, name="無いツール", start_command=str(tools / "zz" / "start.bat")))
        tm.save_pc(path, tm.MasterPc(0, login_id="user-01", pc_name="PC-001", tool_nos=(nos[0], nos[2])))
        reg.set_pc_setting(reg.TOOL_MASTER_KEY, str(path))
        return 0
    if op == "sync":
        tm.sync()
    dump(reg)
    return 0


if __name__ == "__main__":
    sys.exit(main())
