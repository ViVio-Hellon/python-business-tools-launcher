"""連携契約 v1 の試験用の偽ツール (contract/fakes/fake_tool.py) が契約どおりに振る舞うか (段階A)

偽ツールは契約確認スクリプトとランチャーの試験の土台なので、それ自体を確かめておく。
PowerShell があれば、契約確認スクリプトも偽ツールに対して動かす。
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FAKE = ROOT / "contract" / "fakes" / "fake_tool.py"
CHECK = ROOT / "contract" / "contract_check.ps1"


class FakeToolTests(unittest.TestCase):

    def setUp(self) -> None:
        self.state = tempfile.mkdtemp()
        self.env = {**os.environ, "FAKE_TOOL_STATE_DIR": self.state}
        self.addCleanup(self.run_once, "ok", "--stop", "--force")

    def start(self, behavior: str, *args: str) -> subprocess.Popen:
        proc = subprocess.Popen([sys.executable, str(FAKE), "--behavior", behavior, *args],
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
                                encoding="utf-8", env=self.env)
        self.addCleanup(lambda: proc.poll() is None and proc.kill())
        return proc

    def run_once(self, behavior: str, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run([sys.executable, str(FAKE), "--behavior", behavior, *args],
                              capture_output=True, text=True, encoding="utf-8", env=self.env,
                              timeout=20)

    def ready(self, proc: subprocess.Popen) -> dict:
        while True:
            line = proc.stdout.readline()
            self.assertTrue(line, "ready の前に標準出力が閉じた")
            event = json.loads(line)
            if event["event"] != "progress":
                return event

    def test_ブラウザ版_ready_health_status_stop(self) -> None:
        proc = self.start("ok", "--browser", "--launcher-protocol", "1")
        event = self.ready(proc)
        self.assertEqual((event["protocol"], event["event"], event["mode"], event["reused"]),
                         (1, "ready", "browser", False))
        with urllib.request.urlopen(event["url"] + "api/health", timeout=5) as res:
            health = json.load(res)
        self.assertEqual((health["app_id"], health["pid"], health["ready"]),
                         (event["app_id"], event["pid"], True))
        status = self.run_once("ok", "--status")
        self.assertEqual(status.returncode, 0)
        self.assertEqual(json.loads(status.stdout)["state"], "ready")
        text = self.run_once("ok", "--status", "--text")
        self.assertIn(event["url"], text.stdout.strip().splitlines()[-1])
        stop = self.run_once("ok", "--stop")
        self.assertEqual((stop.returncode, stop.stdout.splitlines()[0]), (0, "止めました"))
        self.assertEqual(proc.wait(10), 0)
        self.assertEqual(self.run_once("ok", "--status").returncode, 1)

    def test_2つ目は再利用_別モードはエラー(self) -> None:
        first = self.ready(self.start("ok", "--launcher-protocol", "1"))
        again = self.start("ok", "--launcher-protocol", "1")
        event = self.ready(again)
        self.assertEqual((event["reused"], event["pid"]), (True, first["pid"]))
        self.assertEqual(again.wait(10), 0)
        other = self.start("ok", "--browser", "--launcher-protocol", "1")
        event = self.ready(other)
        self.assertEqual((event["event"], event["code"]), ("error", "already_running_other_mode"))
        self.assertNotEqual(other.wait(10), 0)

    def test_処理中は3で断り_forceで止まる(self) -> None:
        proc = self.start("busy", "--launcher-protocol", "1")
        self.ready(proc)
        stop = self.run_once("ok", "--stop")
        self.assertEqual(stop.returncode, 3)
        self.assertIsNone(proc.poll(), "処理中なのに止まった")
        self.assertEqual(self.run_once("ok", "--stop", "--force").returncode, 0)
        proc.wait(10)

    def test_応答なしと途中で落ちる(self) -> None:
        silent = self.start("silent", "--browser", "--launcher-protocol", "1")
        self.assertEqual(json.loads(silent.stdout.readline())["event"], "progress")
        time.sleep(1.0)
        self.assertIsNone(silent.poll())
        self.assertEqual(self.run_once("ok", "--status").returncode, 2)
        crash = self.start("crash", "--launcher-protocol", "1")
        self.assertEqual(crash.wait(10), 1)
        self.assertNotIn('"ready"', crash.stdout.read())

    def test_試験の環境変数で処理中になる(self) -> None:
        """連携契約 v1 §9: LAUNCHER_CONTRACT_TEST_BUSY=1 と --launcher-protocol 1 の両方のときだけ。"""
        self.env["LAUNCHER_CONTRACT_TEST_BUSY"] = "1"
        plain = self.start("ok")                # --launcher-protocol が無い: 処理中にしない
        time.sleep(1.0)
        self.assertEqual(json.loads(self.run_once("ok", "--status").stdout)["state"], "ready")
        self.assertEqual(self.run_once("ok", "--stop").returncode, 0)
        plain.wait(10)
        proc = self.start("ok", "--launcher-protocol", "1")
        self.ready(proc)
        self.assertEqual(json.loads(self.run_once("ok", "--status").stdout)["state"], "busy")
        self.assertEqual(self.run_once("ok", "--stop").returncode, 3)
        self.assertEqual(self.run_once("ok", "--stop", "--force").returncode, 0)
        proc.wait(10)

    def test_窓だけのツールはブラウザ版の起動をerrorで断る(self) -> None:
        refused = self.run_once("ok", "--desktop-only", "--browser", "--launcher-protocol", "1")
        self.assertEqual(refused.returncode, 1)
        self.assertEqual(json.loads(refused.stdout.splitlines()[-1])["code"], "config_error")
        proc = self.start("ok", "--desktop-only", "--launcher-protocol", "1")
        event = self.ready(proc)
        self.assertEqual((event["event"], event["mode"]), ("ready", "desktop"))
        self.assertNotIn("url", event)

    def test_確認スクリプトはBOM付きUTF8(self) -> None:
        """日本語の Windows PowerShell 5.1 は、BOM の無い UTF-8 を CP932 として読む。"""
        self.assertTrue(CHECK.read_bytes().startswith(b"\xef\xbb\xbf"))

    def test_標準出力を閉じても動き続ける(self) -> None:
        proc = self.start("ok", "--launcher-protocol", "1")
        self.ready(proc)
        proc.stdout.close()
        time.sleep(1.0)
        self.assertIsNone(proc.poll())
        self.assertEqual(self.run_once("ok", "--status").returncode, 0)


@unittest.skipUnless(shutil.which("pwsh") or shutil.which("powershell"), "PowerShell が要る")
class ContractCheckTests(unittest.TestCase):

    def run_check(self, behavior: str, *extra: str, fake_args: tuple = ()) -> subprocess.CompletedProcess:
        shell = shutil.which("pwsh") or shutil.which("powershell")
        items = ",".join(f"'{a}'" for a in (str(FAKE), "--behavior", behavior, *fake_args))
        command = (f"& '{CHECK}' -Exe '{sys.executable}' -ExeArgs @({items}) "
                   f"-AppId fake.contract-tool -ReadyTimeoutSec 8 {' '.join(extra)}; exit $LASTEXITCODE")
        env = {**os.environ, "FAKE_TOOL_STATE_DIR": tempfile.mkdtemp()}
        return subprocess.run([shell, "-NoLogo", "-NoProfile", "-Command", command],
                              capture_output=True, text=True, encoding="utf-8", env=env, timeout=300)

    def test_契約どおりなら合格(self) -> None:
        result = self.run_check("ok")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("不合格 0", result.stdout)

    def test_窓だけのツールも合格(self) -> None:
        result = self.run_check("ok", "-Modes desktop", fake_args=("--desktop-only",))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("[対象外] デスクトップ版 別モードの起動", result.stdout)
        if os.name == "nt":      # ほかの OS では待ち受けのポートを調べられず、別の項目が残る
            strict = self.run_check("ok", "-Modes desktop", "-Strict", fake_args=("--desktop-only",))
            self.assertEqual(strict.returncode, 0, strict.stdout + strict.stderr)

    def test_窓だけのツールを両モードで確かめると不合格(self) -> None:
        """-Modes を付け忘れても、合格に見えないこと。"""
        result = self.run_check("ok", fake_args=("--desktop-only",))
        self.assertEqual(result.returncode, 1, result.stdout)

    def test_応答なしと途中で落ちるは不合格(self) -> None:
        for behavior in ("silent", "crash"):
            with self.subTest(behavior=behavior):
                result = self.run_check(behavior, "-Modes browser")
                self.assertEqual(result.returncode, 1, result.stdout)


if __name__ == "__main__":
    unittest.main()
