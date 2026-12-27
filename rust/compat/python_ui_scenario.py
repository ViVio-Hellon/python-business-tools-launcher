"""C5 の画面の操作の試験の Python 側: いまの Python 版のバーと設定画面を、同じ順に動かして結果を JSON で出す。
Rust 版は rust/compat/ui_drive.ps1 が本物のボタンを押して同じ順に動かし、結果を比べる。

手順: 日報入力を起動 → もう一度押す (前に出す・二重に起動しない) → ツール停止 (確かめて「はい」) →
      在庫照会を起動 → ツール停止 (処理中で断られる) → 強制終了 → 設定 (5つの見出し) → この端末のモードを変えて保存 → 終了
確かめの窓 (messagebox) は、Rust 版で押すボタンと同じ答えを返すように差し替える。一時フォルダーだけを使う。

    python python_ui_scenario.py <結果の JSON の道>
"""
from __future__ import annotations

import json
import os
import sys
import time
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
os.environ["USERNAME"] = "user-01"
os.environ["COMPUTERNAME"] = "PC-001"
from compare_legacy import Env, health_pid, make_tool, wait_port_free  # noqa: E402

OUT = Path(sys.argv[1]).resolve()


def main() -> int:
    env = Env()
    tools = env.dir / "tools"
    daily = make_tool(tools, "sample.daily")
    stock = make_tool(tools, "sample.stock", busy=True)
    from launcher import tool_registry
    for spec, name in ((daily, "日報入力"), (stock, "在庫照会")):
        tool_registry.save(tool_registry.Tool(app_id=spec["app_id"], display_name=name, start_command=spec["start"],
                                              port=spec["port"], stop_method="auto", ui_mode="browser"))
    from tkinter import messagebox
    from launcher.ui import bar as bar_module
    from launcher.ui.settings_dialog import SettingsDialog
    asked: list[str] = []

    def yes(title, message, **_k):
        asked.append(message)
        return True
    mock.patch.object(messagebox, "askyesno", side_effect=yes).start()
    mock.patch.object(messagebox, "askyesnocancel", side_effect=yes).start()
    mock.patch.object(messagebox, "showinfo", return_value=None).start()
    mock.patch.object(messagebox, "showwarning", return_value=None).start()
    manager = env.manager()
    bar = bar_module.LauncherBar(manager)
    root = bar.root
    r: dict = {}

    def pump(cond, seconds=60.0) -> bool:
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            root.update()
            if cond():
                return True
            time.sleep(0.1)
        return False

    # 1. 起動
    bar.on_select("sample.daily")
    def started(spec, app_id):
        return (health_pid(spec["port"]) != 0 and app_id in manager.running
                and app_id not in manager.status.starting_ids)
    r["start_ok"] = pump(lambda: started(daily, "sample.daily"))
    pid = health_pid(daily["port"])
    # 2. もう一度押す: 二重に起動しない
    bar.on_select("sample.daily")
    pump(lambda: False, 3)
    r["second_click_same_pid"] = health_pid(daily["port"]) == pid and pid != 0
    # 3. ツール停止 (確かめて「はい」)
    asked.clear()
    bar.on_stop_tool()
    r["stop_asked"] = any("終了しますか" in a for a in asked)
    r["stop_ok"] = pump(lambda: health_pid(daily["port"]) == 0 and "sample.daily" not in manager.running, 60)
    # 4. 処理中で断られる → 強制終了
    bar.on_select("sample.stock")
    r["busy_started"] = pump(lambda: started(stock, "sample.stock"))
    pump(lambda: False, 1)
    asked.clear()
    bar.on_stop_tool()
    r["busy_refused"] = pump(lambda: any("強制終了" in a for a in asked), 60)
    r["force_ok"] = pump(lambda: health_pid(stock["port"]) == 0 and "sample.stock" not in manager.running, 60)
    # 5. 設定: 5つの見出しと保存
    result: dict = {}

    def inside():
        d = holder["d"]
        names = []
        for key in ("tools", "pcs", "local", "records", "password"):
            d.show_section(key)
            root.update()
            names.append(key)
        result["sections"] = len(names)
        d.mode_var.set("TESTMODE")
        d.save()

    holder: dict = {}
    orig = SettingsDialog.__init__

    def hooked(self, *a, **k):
        holder["d"] = self
        root.after(1500, inside)
        orig(self, *a, **k)
    SettingsDialog.__init__ = hooked
    SettingsDialog(root)
    SettingsDialog.__init__ = orig
    r["sections_ok"] = result.get("sections") == 5
    r["save_ok"] = tool_registry.get_pc_setting("pc_mode") == "TESTMODE"
    # 6. 終了 (動いているツールが無いので、聞かずに閉じる)
    closed = {"v": False}
    orig_destroy = root.destroy

    def destroy():
        closed["v"] = True
        orig_destroy()
    root.destroy = destroy
    bar.on_close()
    r["quit_ok"] = closed["v"]
    for spec in (daily, stock):
        wait_port_free(spec["port"], 5)
    OUT.write_text(json.dumps(r, ensure_ascii=False, indent=1), encoding="utf-8")
    print(json.dumps(r, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
