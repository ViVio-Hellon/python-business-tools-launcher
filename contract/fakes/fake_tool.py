"""連携契約 v1 の試験用の偽ツール (段階A)

本物のツールの代わりに、契約どおり (または、わざと契約から外れて) 振る舞う。
契約確認スクリプト (contract/contract_check.ps1) と、ランチャーの試験で使う。
標準ライブラリだけで動く。

    python fake_tool.py --behavior ok [--app-id X] [--browser] [--launcher-protocol 1]
    python fake_tool.py --behavior ok --status [--text]
    python fake_tool.py --behavior ok --stop [--force]

--behavior
    ok      契約どおりの新方式のツール
    silent  起動しても ready も error も出さず、動き続ける (応答なし)
    busy    処理中のツール。--stop は 3 で断る。--stop --force で止まる
            (ok でも、LAUNCHER_CONTRACT_TEST_BUSY=1 と --launcher-protocol 1 の
            両方を付けて起動すると busy になる: 連携契約 v1 §9)
    crash   起動の途中で ready も error も出さずに落ちる (終了コード 1)

--desktop-only
    窓だけのツール (photo-cleaner・Ainputcollect の形)。--browser で起動されたら
    error (config_error) を出して 1 で終わる

状態は FAKE_TOOL_STATE_DIR (無ければ一時フォルダー) の <app_id>.json に置く。
"""
from __future__ import annotations

import argparse
import http.server
import json
import os
import signal
import socketserver
import sys
import tempfile
import threading
import time
from pathlib import Path

VERSION = "0.1.0-fake"
PROTOCOL = 1


# ------------------------------------------------------------------
# 出力 (標準出力は通知だけ。書けなくても止まらない: 契約 §3)
# ------------------------------------------------------------------
def emit(event: dict) -> None:
    try:
        sys.stdout.write(json.dumps(event, ensure_ascii=False) + "\n")
        sys.stdout.flush()
    except (OSError, ValueError):
        pass


def say(text: str) -> None:
    try:
        sys.stdout.write(text + "\n")
        sys.stdout.flush()
    except (OSError, ValueError):
        pass


def log(text: str) -> None:
    try:
        sys.stderr.write(f"[fake_tool {os.getpid()}] {text}\n")
        sys.stderr.flush()
    except (OSError, ValueError):
        pass


# ------------------------------------------------------------------
# 状態ファイルとプロセス
# ------------------------------------------------------------------
def state_dir() -> Path:
    folder = Path(os.environ.get("FAKE_TOOL_STATE_DIR") or Path(tempfile.gettempdir()) / "fake_tool_state")
    folder.mkdir(parents=True, exist_ok=True)
    return folder


def state_path(app_id: str) -> Path:
    return state_dir() / f"{app_id}.json"


def stop_request_path(app_id: str) -> Path:
    return state_dir() / f"{app_id}.stop"


def pid_alive(pid: int) -> bool:
    if pid <= 0:
        return False
    if os.name == "nt":
        import ctypes

        kernel32 = ctypes.windll.kernel32
        handle = kernel32.OpenProcess(0x1000, False, pid)   # PROCESS_QUERY_LIMITED_INFORMATION
        if not handle:
            return False
        code = ctypes.c_ulong()
        ok = kernel32.GetExitCodeProcess(handle, ctypes.byref(code))
        kernel32.CloseHandle(handle)
        return bool(ok) and code.value == 259                # STILL_ACTIVE
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    try:
        stat = Path(f"/proc/{pid}/stat").read_text()
        return stat.rpartition(")")[2].split()[0] != "Z"
    except OSError:
        return True


def read_state(app_id: str) -> dict | None:
    """動いているツールの状態。PID と起動時刻の組が合わなければ None (契約 §5)。"""
    try:
        data = json.loads(state_path(app_id).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if not pid_alive(int(data.get("pid", 0))):
        return None
    return data


def write_state(app_id: str, data: dict) -> None:
    target = state_path(app_id)
    temp = target.with_suffix(f".{os.getpid()}.tmp")
    temp.write_text(json.dumps(data), encoding="utf-8")
    os.replace(temp, target)


# ------------------------------------------------------------------
# 起動
# ------------------------------------------------------------------
class _Health(http.server.BaseHTTPRequestHandler):
    info: dict = {}

    def do_GET(self) -> None:          # noqa: N802
        if self.path.split("?")[0] == "/api/health":
            body = json.dumps(self.info).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json; charset=utf-8")
        else:
            body = "<!DOCTYPE html><title>fake</title>".encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args) -> None:
        pass


def run(args) -> int:
    app_id, mode = args.app_id, ("browser" if args.browser else "desktop")
    managed = args.launcher_protocol == "1"
    base = {"protocol": PROTOCOL, "app_id": app_id, "mode": mode, "version": args.fake_version}

    if args.desktop_only and mode == "browser":
        emit(dict(base, event="error", pid=os.getpid(), code="config_error",
                  message="このツールにブラウザ版はありません"))
        return 1

    current = read_state(app_id)
    if current is not None:
        if current.get("mode") == mode:
            event = dict(base, event="ready", pid=current["pid"], reused=True)
            if current.get("url"):
                event["url"] = current["url"]
            emit(event)
            return 0
        emit(dict(base, event="error", pid=os.getpid(), code="already_running_other_mode",
                  message=f"{current.get('mode')} 版が動いています"))
        return 1

    if managed:
        emit(dict(base, event="progress", pid=os.getpid(), message="準備しています"))
    if args.behavior == "crash":
        time.sleep(0.3)
        log("起動の途中で落ちます (crash)")
        return 1

    stop_request_path(app_id).unlink(missing_ok=True)
    url = ""
    server = None
    if mode == "browser":
        # ポート0で bind し、そのリスナーをそのまま使う (契約 §4)
        _Health.info = {"status": "ok", "app_id": app_id, "pid": os.getpid(),
                        "ready": True, "version": args.fake_version}
        server = socketserver.ThreadingTCPServer(("127.0.0.1", 0), _Health)
        server.daemon_threads = True
        url = f"http://127.0.0.1:{server.server_address[1]}/"
        threading.Thread(target=server.serve_forever, daemon=True).start()

    behavior = args.behavior
    if managed and os.environ.get("LAUNCHER_CONTRACT_TEST_BUSY") == "1":
        # 試験のときだけ処理中にする方法 (連携契約 v1 §9)。--launcher-protocol 1 と両方のときだけ
        behavior = "busy"
    write_state(app_id, {"pid": os.getpid(), "mode": mode, "url": url,
                         "behavior": behavior, "started": time.time()})
    if args.behavior != "silent":
        event = dict(base, event="ready", pid=os.getpid(), reused=False)
        if url:
            event["url"] = url
        emit(event)
    log(f"動いています ({mode}{' ' + url if url else ''})")

    try:
        while not stop_request_path(app_id).exists():
            time.sleep(0.1)
    finally:
        if server is not None:
            server.shutdown()
        stop_request_path(app_id).unlink(missing_ok=True)
        try:
            data = json.loads(state_path(app_id).read_text(encoding="utf-8"))
            if data.get("pid") == os.getpid():
                state_path(app_id).unlink(missing_ok=True)
        except (OSError, ValueError):
            pass
    log("止まりました")
    return 0


# ------------------------------------------------------------------
# 状態確認・停止
# ------------------------------------------------------------------
def status(args) -> int:
    current = read_state(args.app_id)
    if current is None:
        state, code, message = "stopped", 1, "動いていません"
    elif current.get("behavior") == "busy":
        state, code, message = "busy", 0, "処理中です"
    elif current.get("behavior") == "silent":
        state, code, message = "starting", 2, "準備中です"
    else:
        state, code, message = "ready", 0, "使えます"
    url = (current or {}).get("url", "")
    if args.text:
        say(f"{message}({url})" if url and code == 0 else message)
        return code
    data = {"protocol": PROTOCOL, "app_id": args.app_id, "state": state,
            "mode": (current or {}).get("mode", ""), "pid": (current or {}).get("pid", 0),
            "message": message}
    if url:
        data["url"] = url
    emit(data)
    return code


def stop(args) -> int:
    current = read_state(args.app_id)
    if current is None:
        say("動いていません")
        return 0
    pid = int(current["pid"])
    if current.get("behavior") == "busy" and not args.force:
        say("実行中の処理があります: 取り込み")
        return 3
    if args.force:
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError:
            pass
    else:
        stop_request_path(args.app_id).write_text("stop", encoding="utf-8")
    deadline = time.monotonic() + 10
    while pid_alive(pid) and time.monotonic() < deadline:
        time.sleep(0.1)
    if pid_alive(pid):
        say("止められませんでした")
        return 1
    state_path(args.app_id).unlink(missing_ok=True)
    say("強制終了しました" if args.force else "止めました")
    return 0


def _utf8_streams() -> None:
    """標準出力・標準エラーを UTF-8 (BOM なし) にする (契約 §3)。

    Windows の Python は、パイプへ書くときの文字コードがその PC の既定 (cp1252・cp932
    など) になる。日本語を書けずに行ごと消えていた (Windows の試験で見つかった)。
    """
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError, OSError):
            pass


def main(argv=None) -> int:
    _utf8_streams()
    parser = argparse.ArgumentParser()
    parser.add_argument("--behavior", choices=("ok", "silent", "busy", "crash"), default="ok")
    parser.add_argument("--app-id", default="fake.contract-tool")
    parser.add_argument("--browser", action="store_true")
    parser.add_argument("--desktop-only", action="store_true")
    parser.add_argument("--fake-version", default=VERSION)
    parser.add_argument("--launcher-protocol", default="")
    parser.add_argument("--status", action="store_true")
    parser.add_argument("--text", action="store_true")
    parser.add_argument("--stop", action="store_true")
    parser.add_argument("--force", action="store_true")
    args = parser.parse_args(argv)
    if args.status:
        return status(args)
    if args.stop:
        return stop(args)
    return run(args)


if __name__ == "__main__":
    sys.exit(main())
