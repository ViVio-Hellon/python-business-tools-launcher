"""C5 の見本: いまの Python 版のランチャーの画面を、Windows で写す (バー・設定画面・起動中の窓)。

* 一時フォルダーの設定DB・マスタ・偽ツールだけを使う (本物には触らない)
* PC 名・ログインID・ツール名はすべて作り物 (PC-001 / user-01 など)
* 写した画像は <出力フォルダー>/*.png

    python python_screens.py <出力フォルダー>
"""
from __future__ import annotations

import os
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
os.environ["USERNAME"] = "user-01"
os.environ["COMPUTERNAME"] = "PC-001"

from compare_legacy import Env, make_tool  # noqa: E402

OUT = Path(sys.argv[1]).resolve()
OUT.mkdir(parents=True, exist_ok=True)

SHOT = r"""
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$b = [System.Windows.Forms.SystemInformation]::VirtualScreen
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.Left, $b.Top, 0, 0, $bmp.Size)
$bmp.Save($args[0], [System.Drawing.Imaging.ImageFormat]::Png)
"""


def shot(root, name: str) -> None:
    root.update()
    time.sleep(0.4)
    root.update()
    script = OUT / "_shot.ps1"
    script.write_text(SHOT, encoding="utf-8")
    subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(script),
                    str(OUT / f"{name}.png")], check=False, timeout=60)
    print("shot", name, flush=True)


def main() -> int:
    env = Env()
    tools = env.dir / "tools"
    specs = [
        ("sample.daily", "日報入力", {}),
        ("sample.stock", "在庫照会", {}),
        ("sample.quality", "品質記録", {}),
        ("sample.drawing", "図面ビューア", {}),
    ]
    from launcher import tool_master, tool_registry
    made = []
    for app_id, name, _ in specs:
        spec = make_tool(tools, app_id)
        made.append((spec, name))
    # 1つは起動に時間がかかる (起動中の窓を写す)
    slow = made[0][0]
    start = Path(slow["start"])
    text = start.read_text(encoding="ascii", errors="replace")
    assert '"--app-root"' in text, text
    start.write_text(text.replace('"--app-root"', '"--ready-after" "25" "--app-root"', 1), encoding="ascii")
    for spec, name in made:
        tool_registry.save(tool_registry.Tool(app_id=spec["app_id"], display_name=name, start_command=spec["start"],
                                              port=spec["port"], stop_method="auto", ui_mode="browser"))
    # マスタ (PC ごとの表示の表を写すため)。PC 名・ログインIDは作り物
    master = env.dir / "share" / "launcher_ツール管理マスタ.sqlite3"
    tool_master.ensure(master)
    nos = [tool_master.save_tool(master, tool_master.MasterTool(0, name=name, start_command=spec["start"],
                                                                 app_id=spec["app_id"]))
           for spec, name in made]
    pcs = [("PC-001", "user-01", nos), ("PC-002", "user-02", nos[:2]), ("PC-003", "", nos[1:3]), ("", "user-04", [])]
    for pc, login, owned in pcs:
        tool_master.save_pc(master, tool_master.MasterPc(0, login_id=login, pc_name=pc, tool_nos=tuple(owned)))
    tool_registry.set_pc_setting(tool_registry.TOOL_MASTER_KEY, str(master))

    from launcher.ui import bar as bar_module
    from launcher.ui.settings_dialog import SettingsDialog
    manager = env.manager()
    bar = bar_module.LauncherBar(manager)
    root = bar.root

    def settings_then_tool() -> None:
        shot(root, "01_bar_idle")

        def inside() -> None:
            dialog = holder["d"]
            shot(root, "02_settings_tools_with_bar")
            dialog.show_section("pcs")
            shot(root, "03_settings_pcs")
            dialog.show_section("local")
            shot(root, "04_settings_local")
            dialog.cancel()

        holder: dict = {}
        orig_init = SettingsDialog.__init__

        def hooked(self, *a, **k):
            holder["d"] = self
            root.after(2500, inside)
            orig_init(self, *a, **k)

        SettingsDialog.__init__ = hooked
        SettingsDialog(root)
        SettingsDialog.__init__ = orig_init
        bar.on_select(slow["app_id"])
        root.after(4000, lambda: shot(root, "05_progress"))
        root.after(4500, lambda: bar.on_select(made[1][0]["app_id"]))
        root.after(14000, lambda: shot(root, "06_bar_running"))
        root.after(15000, settings_while_running)

    def settings_while_running() -> None:
        holder: dict = {}
        orig_init = SettingsDialog.__init__

        def inside() -> None:
            shot(root, "07_settings_with_running_bar")
            holder["d"].cancel()

        def hooked(self, *a, **k):
            holder["d"] = self
            root.after(2500, inside)
            orig_init(self, *a, **k)

        SettingsDialog.__init__ = hooked
        SettingsDialog(root)
        SettingsDialog.__init__ = orig_init
        root.after(500, finish)

    def finish() -> None:
        for spec, _ in made:
            try:
                manager._stop_blocking(spec["app_id"], force=True)
            except Exception as exc:  # noqa: BLE001
                print("stop", exc)
        root.destroy()

    root.after(2000, settings_then_tool)
    root.mainloop()
    return 0


if __name__ == "__main__":
    sys.exit(main())
