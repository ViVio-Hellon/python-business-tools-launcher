"""契約 v1 の EXE の見分け方 (rust/launcher/src/toolswap.rs の MARKS と同じ)。

引数の名前だけでは足りない: コンパイラが短い文字の比較を数値の比較に変えると、EXE の中に文字が残らない。
環境変数の名前 (§9) は OS に文字のまま渡すので、必ず残る。
"""
from pathlib import Path

MARKS = (b"launcher-protocol", b"LAUNCHER_CONTRACT_TEST_BUSY")


def is_contract_exe(p: Path) -> bool:
    data = p.read_bytes()
    return any(m in data for m in MARKS)
