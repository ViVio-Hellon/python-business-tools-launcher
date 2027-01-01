"""「ツールを入れ替える / 元に戻す / 全部のPCに広げる / 全部のPCで元に戻す」の bat を、偽ツールで実際に動かす (Windows の Actions)。

    python swap_e2e.py <一式の zip を展開したフォルダー> <launcher-cli.exe> <fake_tool_exe.exe> <作業フォルダー> <結果の JSON> [local|unc]

local: 日本語と空白を含むフォルダー。守り (失敗の場面・取り違え・処理中・WebView2 なし)・広げる/取り消すまで全部
unc:   \\\\localhost\\ の共有。置く → 切り替える → 起動 → 停止 → 戻す
"""
from __future__ import annotations

import json
import shutil
import sys
import time
import zipfile
from pathlib import Path

from compare_legacy import make_tool
from swap_lib import (BACK, NEW_LAUNCHER, OLD_LAUNCHER, PC, REPO, SPREAD, SWITCH, UNSPREAD, Result, file_hash, make_master, make_share, smb, tree)

KIT, CLI, FAKE, WORK, OUT = (Path(a).resolve() for a in sys.argv[1:6])
VARIANT = sys.argv[6] if len(sys.argv) > 6 else "local"
FAKE_PY = REPO / "contract" / "fakes" / "fake_tool.py"
DB, PHOTO, PACK = "nlm.db-viewer", "app.photo-cleaner", "nlm.packaging-tool"


def make_zip(name: str, app_id: str, version: str, *more: str, exe: str = "Tool.exe", extra: dict[str, bytes] | None = None) -> Path:
    path = WORK / "配る zip" / name
    path.parent.mkdir(parents=True, exist_ok=True)
    top = "道具 一式/"
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        z.write(FAKE, top + exe)
        z.writestr(top + "fake_tool.cfg", "\n".join([sys.executable, str(FAKE_PY), "--app-id", app_id, "--fake-version", version, *more]))
        z.writestr(top + "config/app.json", json.dumps({"app_id": app_id, "version": version}))
        for k, v in (extra or {}).items():
            z.writestr(top + k, v)
    return path


def main() -> int:
    r = Result(OUT)
    unc = VARIANT == "unc"
    real = WORK / ("unc 本体" if unc else "共有 フォルダー")
    folder = real / "業務ツール 統合ランチャー"
    make_share(folder)
    if unc:
        smb("btlswap", real)
        share = Path(r"\\localhost\btlswap\業務ツール 統合ランチャー")
    else:
        share = folder
    more = {"FAKE_TOOL_STATE_DIR": str(WORK / "state"), "LOCALAPPDATA": str(WORK / "appdata"), "BTL_TEST_WEBVIEW2": "yes"}
    # いまのツール (legacy): 本物と同じ窓口を持つ偽ツール
    old_base = (Path(r"\\localhost\btlswap") if unc else real) / "いまの 道具"
    specs = {a: make_tool(old_base, a) for a in (DB, PACK)}
    photo = old_base / "photo-cleaner"   # config の無いツール: フォルダーの名前から app.photo-cleaner になる
    photo.mkdir(parents=True)
    (photo / "start.bat").write_text("@echo off\r\nexit /b 0\r\n", encoding="ascii")
    (photo / "config").mkdir()
    (photo / "config" / "settings.json").write_text(json.dumps({"save_dir": "D:\\out"}), encoding="utf-8")
    (old_base / DB / "配布設定").mkdir()
    (old_base / DB / "配布設定" / "共通.json").write_text("{}", encoding="utf-8")
    for d in (WORK / "appdata" / "DBViewer" / "data", WORK / "appdata" / "DBViewer" / "logs"):
        d.mkdir(parents=True)
        (d / "a.db").write_bytes(b"data")
    master = WORK / "マスタ 置き場" / "ツール管理マスタ.sqlite3"
    make_master(share, master, [{"name": "DBビューア", "start": specs[DB]["start"], "port": specs[DB]["port"]},
                                {"name": "写真整理", "start": str(photo / "start.bat")},
                                {"name": "梱包材ツール", "start": specs[PACK]["start"], "port": specs[PACK]["port"]}])
    pcs = [PC(share, WORK / f"pc{i} ローカル", f"PC-00{i}", CLI, KIT, more) for i in (1, 2, 3)]
    for p in pcs:
        p.python_sync(master)
    p1, p2, p3 = pcs
    before = p1.old_rows()
    r.ok("前提: 3つのツールが前の方式で登録されている", set(before) == {DB, PHOTO, PACK} and all(v["contract"] == "legacy" for v in before.values()), str(list(before)))
    master0, old0 = file_hash(master), tree(old_base)
    code, _ = p1.bat("共有に置く.bat", "--home", f'"{share}"', folder=KIT)
    r.ok("一式を共有に置く", code == 0 and all((share / "app" / b).is_file() for b in (SWITCH, BACK, SPREAD, UNSPREAD)))
    a1 = make_zip("DBビューア 3.0.0.zip", DB, "3.0.0")

    def untouched(pc: PC, rows: dict) -> bool:
        tools = share / "app" / "tools"
        left = [x.name for x in tools.iterdir()] if tools.is_dir() else []
        return pc.old_rows() == rows and not left and file_hash(master) == master0 and tree(old_base) == old0

    code, text = p1.swap(a1)
    r.ok("まだ新しいランチャーでない PC では、理由を出して何も変えない", code != 0 and "新しいランチャー" in text and p1.old_rows() == before)
    code, _ = p1.bat(NEW_LAUNCHER)
    r.ok("この PC を新しいランチャーにする", code == 0 and p1.launcher_running())

    if not unc:
        guards(r, p1, before, untouched, a1)

    # ---- 切り替える (いまのツールが動いている → 閉じてから)
    st = p1.call("start", DB, "--timeout", "60")
    r.ok("前の版を起動しておく", st.get("ok"), str(st))
    code, text = p1.swap(a1)
    now = p1.rows()[DB]
    new_dir = share / "app" / "tools" / DB / "3.0.0"
    r.ok("入れ替える", code == 0 and now["contract"] == "1" and "3.0.0" in now["start_command"], text)
    r.ok("前の版は閉じた", not p1_legacy_alive(specs[DB]["port"]))
    r.ok("新しい版は別のフォルダー・前のフォルダーは変わらない", (new_dir / "Tool.exe").is_file() and tree(old_base) == old0)
    r.ok("いまのフォルダーの設定を引き継いだ", (new_dir / "配布設定" / "共通.json").is_file())
    r.ok("手元のデータの写しがある (記録は写さない)", any((d / "1_DBViewer" / "data" / "a.db").is_file() and not (d / "1_DBViewer" / "logs").exists() and (d / "launcher.db").is_file()
                                          for d in (p1.local / "backup" / "tools").glob("nlm.db-viewer_*")))
    r.ok("ランチャーを起動し直した", p1.launcher_running())
    others = {k: v for k, v in p1.old_rows().items() if k != DB}
    r.ok("ほかのツールの行は変わらない", others == {k: v for k, v in before.items() if k != DB})
    r.ok("共有のマスタは変わらない", file_hash(master) == master0)
    st = p1.call("start", DB, "--timeout", "60")
    r.ok("新しい版を起動できる", st.get("ok") and st.get("contract") == "1", str(st))
    st = p1.call("stop", DB)
    r.ok("新しい版を止められる", st.get("stopped"), str(st))
    r.ok("ランチャーを起動し直しても (マスタを反映しても) 新しい版のまま", p1.start_launcher() and p1.rows()[DB]["contract"] == "1")
    for p, python in ((p2, False), (p3, True)):
        p.python_sync(master)
        r.ok(f"ほかの PC ({p.name}) は前の版のまま", p.old_rows() == before)
    if not unc:
        more_versions(r, p1, p2, p3, share, master, before, specs)
    # ---- 戻す
    code, text = p1.bat(BACK, "--choose", DB)
    r.ok("元に戻す (行が入れ替える前とまったく同じ)", code == 0 and p1.old_rows() == before, text)
    r.ok("戻したあと、新しい版のフォルダーもデータも消えない", (new_dir / "Tool.exe").is_file() and (WORK / "appdata" / "DBViewer" / "data" / "a.db").is_file())
    st = p1.call("start", DB, "--timeout", "60")
    st2 = p1.call("stop", DB)
    r.ok("戻した前の版を起動・停止できる", st.get("ok") and st.get("contract") == "legacy" and st2.get("stopped"), f"{st} {st2}")
    code, text = p1.bat(BACK, "--choose", DB)
    r.ok("戻すものが無いときは理由を出す", code != 0 and "ありません" in text)
    # ---- ランチャーごと Python 版へ戻す: 入れ替えたツールも前の行に直して渡す
    code, _ = p1.swap(a1)
    code2, _ = p1.bat(OLD_LAUNCHER)
    r.ok("元のランチャーに戻すと、ツールも前の版に戻る", code == 0 and code2 == 0 and p1.old_rows() == before)
    p1.close_launcher()
    if not unc:
        r.ok("最後まで、いまのツールのフォルダーは変わっていない", tree(old_base) == old0)
        r.ok("Start.vbs は変わっていない・current.txt は作っていない", file_hash(share / "Start.vbs") == file_hash(REPO / "Start.vbs") and not (share / "app" / "current.txt").exists())
    for p in pcs:
        p.close_launcher()
    if unc:
        smb("btlswap", None)
    return r.finish()


def p1_legacy_alive(port: int) -> bool:
    from compare_legacy import health_pid
    return bool(health_pid(port))


def guards(r: Result, p1: PC, before: dict, untouched, a1: Path) -> None:
    """失敗の場面と取り違え: どれも、何も変わらず、ランチャーは動いたまま"""
    def same(name: str, code: int, text: str, word: str) -> None:
        r.ok(name, code != 0 and word in text and untouched(p1, before) and p1.launcher_running(), text)

    plain = WORK / "配る zip" / "文書だけ.zip"
    with zipfile.ZipFile(plain, "w") as z:
        z.writestr("readme.txt", "x")
    same("zip の取り違え: EXE の無い zip", *p1.swap(plain), "EXE がありません")
    source = WORK / "配る zip" / "前の方式.zip"
    with zipfile.ZipFile(source, "w") as z:
        z.write(sys.executable, "python.exe")
    same("zip の取り違え: 新しい方式でない EXE", *p1.swap(source), "新しい方式")
    broken = WORK / "配る zip" / "こわれた.zip"
    broken.write_bytes(a1.read_bytes()[: a1.stat().st_size // 2])
    same("壊れた zip", *p1.swap(broken), "zip として読めません")
    same("zip の取り違え: 登録していないツール", *p1.swap(make_zip("知らない.zip", "nlm.unknown", "1.0.0")), "登録されていません")
    same("zip の取り違え: 試し用", *p1.swap(make_zip("試し.zip", DB + ".trial", "1.0.0")), "試し")
    both = WORK / "配る zip" / "まとめ.zip"
    with zipfile.ZipFile(both, "w") as z:
        z.write(a1, "1.zip")
        z.write(a1, "2.zip")
    same("zip の取り違え: いくつもまとめた zip", *p1.swap(both), "まとめた")
    code, text = p1.bat(SWITCH)
    same("zip が無い", code, text, "zip")
    same("窓だけのツールで WebView2 が無い", *p1.swap(make_zip("写真.zip", "photo-cleaner", "2.0.0", "--desktop-only", exe="PhotoCleaner.exe"), BTL_TEST_WEBVIEW2="none"), "WebView2")
    for point, word in (("tool_place", "試験"), ("tool_backup", "写し"), ("tool_start", "試しに起動"), ("tool_commit", "試験")):
        same(f"途中の失敗: {point}", *p1.swap(a1, BTL_TEST_FAIL=point), word)
    same("新しい版が起動の途中で落ちる", *p1.swap(make_zip("落ちる.zip", DB, "9.0.0", "--behavior", "crash")), "試しに起動")


def more_versions(r: Result, p1: PC, p2: PC, p3: PC, share: Path, master: Path, before: dict, specs: dict) -> None:
    # ---- 処理中のツールは、閉じずにやめる
    st = p1.call("start", DB, "--timeout", "60", LAUNCHER_CONTRACT_TEST_BUSY="1")
    was = p1.rows()
    code, text = p1.bat(BACK, "--choose", DB)
    r.ok("処理中のツールは閉じずに、戻すのをやめる", st.get("ok") and code != 0 and "閉じられません" in text and p1.rows() == was and p1.call("status", DB).get("code") == 0, text)
    a2 = make_zip("DBビューア 3.1.0.zip", DB, "3.1.0")
    code, text = p1.swap(a2)
    r.ok("処理中のツールは閉じずに、入れ替えをやめる", code != 0 and p1.rows() == was and not (share / "app" / "tools" / DB / "3.1.0").exists(), text)
    p1.call("stop", DB, "--force")
    # ---- さらに新しい版 → 1つ前 (3.0.0) に戻る
    code, _ = p1.swap(a2)
    r.ok("さらに新しい版へ", code == 0 and "3.1.0" in p1.rows()[DB]["start_command"])
    code, text = p1.swap(a2)
    r.ok("同じ zip をもう一度: もうこの版", code == 0 and "もうこの版" in text)
    code, _ = p1.bat(BACK, "--choose", DB)
    r.ok("戻すと1つ前の新しい版", code == 0 and "3.0.0" in p1.rows()[DB]["start_command"] and p1.rows()[DB]["contract"] == "1")
    # ---- 窓だけのツール (登録は前の版のフォルダー名から)・WebView2 が無い PC
    code, _ = p1.swap(WORK / "配る zip" / "写真.zip")
    saved = json.loads((share / "app" / "tools" / "photo-cleaner" / "2.0.0" / "config" / "settings.json").read_text(encoding="utf-8")) if code == 0 else {}
    r.ok("窓だけのツールを入れ替え、設定を引き継ぐ", code == 0 and p1.rows()[PHOTO]["contract"] == "1" and saved.get("save_dir") == "D:\\out", str(saved))
    st = p1.call("start", PHOTO, "--timeout", "60")
    st2 = p1.call("stop", PHOTO)
    r.ok("窓だけのツールの起動・停止", st.get("ok") and st2.get("stopped"), f"{st} {st2}")
    code, _ = p1.bat(BACK, "--choose", PHOTO)
    r.ok("窓だけのツールを戻す", code == 0 and p1.old_rows()[PHOTO] == before[PHOTO])
    code, text = p1.swap(make_zip("梱包材.zip", PACK, "5.0.0"), BTL_TEST_WEBVIEW2="none")
    r.ok("WebView2 が無い PC ではブラウザ版になる", code == 0 and p1.rows()[PACK]["launch_mode"] == "browser", text)
    st = p1.call("start", PACK, "--timeout", "60")
    st2 = p1.call("stop", PACK)
    r.ok("ブラウザ版の起動・停止", st.get("ok") and str(st.get("url", "")).startswith("http://127.0.0.1:") and st2.get("stopped"), f"{st} {st2}")
    code, _ = p1.bat(BACK, "--choose", PACK)
    r.ok("ブラウザ版から戻す", code == 0 and p1.old_rows()[PACK] == before[PACK])
    # ---- 全部の PC に広げる → 取り消す
    code, _ = p2.bat(NEW_LAUNCHER)
    time.sleep(4)
    r.ok("2台目を新しいランチャーにしても、ツールは前の版のまま", code == 0 and p2.old_rows() == before)
    m0 = file_hash(master)
    code, text = p2.bat(SPREAD, "--choose", DB)
    r.ok("入れ替えていない PC からは広げられない", code != 0 and file_hash(master) == m0, text)
    code, text = p1.bat(SPREAD, "--choose", DB)
    r.ok("全部の PC に広げる (マスタの写しがある)", code == 0 and any((p1.local / "backup" / "tools").glob("マスタ_*.sqlite3")), text)
    r.ok("2台目も、次の起動で新しい版", p2.start_launcher() and "3.0.0" in p2.rows()[DB]["start_command"] and p2.rows()[DB]["contract"] == "1")
    st = p2.call("start", DB, "--timeout", "60")
    st2 = p2.call("stop", DB)
    r.ok("2台目で起動・停止", st.get("ok") and st2.get("stopped"), f"{st} {st2}")
    p3.python_sync(master)
    r.ok("いまのランチャーの PC (3台目) は前の版のまま", p3.old_rows() == before)
    code, _ = p2.bat(BACK, "--choose", DB)
    r.ok("広げたあとも、1台だけ戻せる (起動し直しても戻ったまま)", code == 0 and p2.start_launcher() and p2.old_rows() == before)
    p1.call("stop", DB)
    code, text = p1.bat(UNSPREAD, "--choose", DB)
    r.ok("全部の PC で元に戻す", code == 0, text)
    r.ok("1台目も、次の起動で前の版", p1.start_launcher() and p1.old_rows() == before)
    p2.close_launcher()
    code, _ = p1.swap(WORK / "配る zip" / "DBビューア 3.0.0.zip")
    r.ok("もう一度入れ替えられる", code == 0 and p1.rows()[DB]["contract"] == "1")


if __name__ == "__main__":
    sys.exit(main())
