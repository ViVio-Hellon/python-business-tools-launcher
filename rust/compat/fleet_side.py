"""C6 の往復試験の Python 側: 更新のため全 PC で止める印を、**いまの Python 版のコード** (launcher/tool_master.py) で読み書きする。
Rust 版の試験 (rust/launcher/tests/fleet_python.rs) が呼ぶ。一時フォルダーのマスタだけを使う。

    python fleet_side.py <local> <home> <master> create
    python fleet_side.py <local> <home> <master> begin <app_id> <name> <start_command>
    python fleet_side.py <local> <home> <master> end <app_id> <start_command>      外した数を出す
    python fleet_side.py <local> <home> <master> marks                               印を JSON で出す
    python fleet_side.py <local> <home> <master> report <app_id> <state> <message>
    python fleet_side.py <local> <home> <master> reports <app_id>                    返事を JSON で出す
    python fleet_side.py <local> <home> <master> force <app_id> <login> <pc>
    python fleet_side.py <local> <home> <master> take <app_id>                       true / false
ログインID と PC 名は環境変数 USERNAME と COMPUTERNAME で決める (Rust 版と同じ)。
"""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from python_side import setup  # noqa: E402


def main() -> int:
    local, home, master, op, *rest = sys.argv[1:]
    _, _, tm, _ = setup(local, home)
    path = Path(master)
    if op == "create":
        tm.ensure(path)
    elif op == "begin":
        tm.begin_maintenance(path, rest[0], rest[1], start_command=rest[2])
    elif op == "end":
        print(tm.end_maintenance(path, rest[0], rest[1]))
    elif op == "marks":
        print(json.dumps({k: vars(v) for k, v in tm.under_maintenance(path).items()}, ensure_ascii=False))
    elif op == "report":
        tm.report(path, rest[0], rest[1], rest[2])
    elif op == "reports":
        print(json.dumps([vars(r) for r in tm.reports(path, rest[0])], ensure_ascii=False))
    elif op == "force":
        tm.request_force(path, rest[0], rest[1], rest[2])
    elif op == "take":
        print(json.dumps(tm.take_force_request(path, rest[0])))
    else:
        raise SystemExit(f"知らない操作: {op}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
