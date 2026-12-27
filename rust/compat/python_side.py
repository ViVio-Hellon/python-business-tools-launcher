"""Rust 版との往復試験の Python 側 (段階C1)。

**いまの Python 版のコード** (リポジトリ直下の launcher/) で、設定DB・パスワード・配布先フォルダ・
ツール管理マスタを作る・読む。Rust 版の試験 (rust/launcher/tests/compat_python.rs) が呼ぶ。

すべて引数で渡した一時フォルダーの中だけで動く。本物の設定DB・共有のマスタには触らない:
* ローカルの領域は BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR で一時フォルダーへ
* 配布先フォルダは app_config.APP_ROOT を一時フォルダー (ホーム) へ向け直す

    python python_side.py make  <local> <home>   作って、作った内容を JSON で出す
    python python_side.py read  <local> <home>   読んで JSON で出す
    python python_side.py touch <local> <home> <app_id> <表示名>   旧版の［保存］で表示名だけ変える
    python python_side.py verify <local> <home> <パスワード>        旧版でパスワードを確かめる
"""
from __future__ import annotations

import json
import os
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


def setup(local: str, home: str):
    os.environ["BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR"] = local
    sys.path.insert(0, str(REPO))
    from launcher import app_config

    real = Path(os.environ.get("LOCALAPPDATA", "")) / "BusinessToolsLauncher"
    assert Path(local).resolve() != real.resolve(), "本物のローカルの領域は使わない"
    app_config.APP_ROOT = Path(home)
    from launcher import distribution, tool_master, tool_registry
    return app_config, distribution, tool_master, tool_registry


def tool_dict(t) -> dict:
    return {k: getattr(t, k) for k in (
        "app_id", "display_name", "order_no", "repository", "start_command", "start_args",
        "stop_command", "work_dir", "port", "health_path", "health_url_override",
        "stop_method", "enabled", "ui_mode")}


def make(local: str, home: str) -> dict:
    app_config, distribution, tool_master, tool_registry = setup(local, home)
    Tool = tool_registry.Tool
    folder = Path(home) / "ツール"
    nippou = folder / "コイルライン用\u3000包装仕様表示" / "start.bat"   # 全角の空白のある道
    viewer = folder / "db-viewer" / "Start.vbs"
    for path in (nippou, viewer):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("@echo off\r\n", encoding="ascii")
    tool_registry.initialize()
    tool_registry.save(Tool(app_id="nlm.all-tools", display_name="日報複合ツール", order_no=10,
                            start_command=str(nippou), start_args="--no-browser", port=8733,
                            stop_method="auto", ui_mode="browser"))
    tool_registry.save(Tool(app_id="nlm.db-viewer", display_name="DBビューア", order_no=20,
                            start_command=str(viewer), port=8790, stop_method="stop_bat"))
    tool_registry.save(Tool(app_id="neon", display_name="NEON COIL ZERO", order_no=30,
                            start_command=str(folder / "neon" / "NEON COIL ZERO.exe"),
                            ui_mode="app", enabled=False))
    tool_registry.set_pc_setting(tool_registry.LOG_DIR_KEY, str(Path(home) / "Log"))
    tool_registry.set_pc_setting(tool_registry.BAR_POSITION_IDLE_KEY, "center")
    distribution.set_password("abcd1234")
    distribution.export_tools(tool_registry.all_tools(include_disabled=True), relative=True,
                              bar_position_idle="center", bar_position_active="bottom_left",
                              log_dir=str(Path(home) / "Log"), tool_master=str(Path(home) / "共通"))
    master = tool_master.path_for(str(Path(home) / "共通"))
    tool_master.ensure(master)
    tool_master.write_catalog(
        master,
        [tool_master.MasterTool(0, name="日報複合ツール", start_command="%DESKTOP%\\日報\\Start.vbs",
                                app_id="nlm.all-tools"),
         tool_master.MasterTool(0, name="DBビューア", start_command=str(viewer), app_id="nlm.db-viewer",
                                port=8790)],
        pcs=[tool_master.MasterPc(0, login_id="", pc_name="NLM-NGY-240601", tool_nos=(-1, -2)),
             tool_master.MasterPc(0, login_id="xfa-line", pc_name="NLM-NGY-240601", tool_nos=(-2,)),
             tool_master.MasterPc(0, login_id="", pc_name="", tool_nos=(-1,))])
    return read(local, home, already=(app_config, distribution, tool_master, tool_registry))


def read(local: str, home: str, already=None) -> dict:
    app_config, distribution, tool_master, tool_registry = already or setup(local, home)
    tool_registry.initialize()   # 旧版が起動したときと同じ (表と列を整え、schema_version を書く)
    db = app_config.settings_db_path()
    import sqlite3
    with sqlite3.connect(db) as conn:
        version = conn.execute("SELECT value FROM schema_meta WHERE key='schema_version'").fetchone()[0]
        columns = [r[1] for r in conn.execute("PRAGMA table_info(tools)")]
        extra = {r[0]: {"contract": r[1], "launch_mode": r[2]} for r in conn.execute(
            "SELECT app_id, contract, launch_mode FROM tools")} if "contract" in columns else {}
    data, problem = distribution.load()
    return {
        "settings_db": str(db),
        "schema_version": version,
        "columns": columns,
        "tools": [tool_dict(t) for t in tool_registry.all_tools(include_disabled=True)],
        "rust_columns": extra,
        "pc_settings": {k: tool_registry.get_pc_setting(k) for k in (
            tool_registry.LOG_DIR_KEY, tool_registry.BAR_POSITION_IDLE_KEY)},
        "distribution": data,
        "distribution_problem": problem,
        "password_file": str(distribution.password_path()),
        "master": str(tool_master.path_for(str(Path(home) / "共通"))),
    }


def main() -> None:
    command, local, home, *rest = sys.argv[1:]
    if command == "make":
        out = make(local, home)
    elif command == "read":
        out = read(local, home)
    elif command == "touch":
        _, _, _, tool_registry = setup(local, home)
        app_id, name = rest
        tool = tool_registry.get(app_id)
        from dataclasses import replace
        tool_registry.save(replace(tool, display_name=name))
        out = {"ok": True}
    elif command == "verify":
        _, distribution, _, _ = setup(local, home)
        out = {"ok": distribution.verify_password(rest[0])}
    else:
        raise SystemExit(f"知らない操作: {command}")
    sys.stdout.write(json.dumps(out, ensure_ascii=False, default=str))


if __name__ == "__main__":
    main()
