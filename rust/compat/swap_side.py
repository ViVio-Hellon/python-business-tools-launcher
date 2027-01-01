"""ツールの入れ替えの試験の Python 側: 設定DB とツール管理マスタを**いまの Python 版のコード**で作り、反映する。一時フォルダーだけを使う。

    python swap_side.py master <home> <master> <ツールの一覧.json>   マスタを作る ([{"name", "start", "port"}])
    python swap_side.py pc <home> <local> <master>                   この PC の設定DB を作り (あれば使い)、マスタを反映する
ログインID と PC 名は環境変数 USERNAME と COMPUTERNAME。
"""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from python_side import setup  # noqa: E402


def main() -> int:
    op, home, *rest = sys.argv[1:]
    if op == "master":
        master, tools = Path(rest[0]), json.loads(Path(rest[1]).read_text(encoding="utf-8"))
        _, _, tm, _ = setup(str(master.parent / "作る用"), home)
        tm.ensure(master)
        nos = [tm.save_tool(master, tm.MasterTool(0, name=t["name"], start_command=t["start"], port=t.get("port"))) for t in tools]
        for pc in ("PC-001", "PC-002", "PC-003"):
            tm.save_pc(master, tm.MasterPc(0, login_id="user-01", pc_name=pc, tool_nos=tuple(nos)))
        return 0
    _, _, tm, reg = setup(rest[0], home)
    reg.initialize()
    reg.set_pc_setting(reg.TOOL_MASTER_KEY, rest[1])
    print(tm.sync())
    return 0


if __name__ == "__main__":
    sys.exit(main())
