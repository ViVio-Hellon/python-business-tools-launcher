"""Edge・WebView2 の画面を、試験から見る・動かす小さな道具 (DevTools の口。websocket-client を使う)。

つないでいる間はブラウザがタブを休ませないことがあるので、見るときだけつなぎ、待っている間はつながない。
"""
from __future__ import annotations

import json
import time
import urllib.request

import websocket   # websocket-client


class Session:
    def __init__(self, url: str) -> None:
        self.ws = websocket.create_connection(url, timeout=20, suppress_origin=True)
        self.n = 0
        self.asked: list[str] = []   # 「このサイトを離れますか」などの問い (Page.enable のあとだけ)。利用者が［はい］を押すのと同じに答える

    def call(self, method: str, **params) -> dict:
        self.n += 1
        self.ws.send(json.dumps({"id": self.n, "method": method, "params": params}))
        while True:
            m = json.loads(self.ws.recv())
            self._answer(m)
            if m.get("id") == self.n:
                if "error" in m:
                    raise RuntimeError(f"{method}: {m['error']}")
                return m.get("result", {})

    def _answer(self, m: dict) -> None:
        if m.get("method") == "Page.javascriptDialogOpening":
            self.asked.append(m["params"].get("type", ""))
            self.ws.send(json.dumps({"id": 10**6 + len(self.asked), "method": "Page.handleJavaScriptDialog", "params": {"accept": True}}))

    def listen(self, seconds: float) -> None:
        """しばらく問いを待って答える (押した・閉じた直後)。画面が無くなったら終わり"""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            self.ws.settimeout(max(0.1, end - time.monotonic()))
            try:
                self._answer(json.loads(self.ws.recv()))
            except websocket.WebSocketTimeoutException:
                break
            except (websocket.WebSocketException, OSError, ValueError):
                return
        self.ws.settimeout(20)

    def js(self, text: str):
        for left in (2, 1, 0):
            try:
                r = self.call("Runtime.evaluate", expression=text, awaitPromise=True, returnByValue=True)
                break
            except RuntimeError as e:
                # ちょうど画面が切り替わった (待ちの画面 → ツールの画面)。切り替わり続けるなら失敗にする
                if left == 0 or "context" not in str(e).lower():
                    raise
                time.sleep(3)
        if "exceptionDetails" in r:
            raise RuntimeError(str(r["exceptionDetails"])[:300])
        return r.get("result", {}).get("value")

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.ws.close()


class Browser:
    """DevTools の口 (127.0.0.1:port)"""

    def __init__(self, port: int) -> None:
        self.base = f"http://127.0.0.1:{port}"
        self.open = urllib.request.build_opener(urllib.request.ProxyHandler({})).open

    def get(self, path: str, method: str = "GET"):
        with self.open(urllib.request.Request(self.base + path, method=method), timeout=5) as r:
            text = r.read().decode("utf-8", "replace")
        try:
            return json.loads(text)
        except ValueError:
            return text

    def wait(self, seconds: float = 30) -> bool:
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            try:
                self.get("/json/version")
                return True
            except OSError:
                time.sleep(0.5)
        return False

    def pages(self) -> list[dict]:
        return [t for t in self.get("/json/list") if t.get("type") == "page" and not t["url"].startswith(("devtools:", "edge:", "chrome:"))]

    def page(self, url: str = "", seconds: float = 30) -> dict | None:
        """url で始まる画面 (無ければ最初の画面)"""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            found = [p for p in self.pages() if p["url"].startswith(url)] if url else [p for p in self.pages() if p["url"] != "about:blank"]
            if found:
                return found[0]
            time.sleep(0.5)
        return None

    def on(self, page: dict) -> Session:
        return Session(page["webSocketDebuggerUrl"])

    def main(self) -> Session:
        return Session(self.get("/json/version")["webSocketDebuggerUrl"])
