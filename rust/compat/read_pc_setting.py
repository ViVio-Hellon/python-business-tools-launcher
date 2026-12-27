"""設定DB の pc_settings の値を1つ出す (試験用・読むだけ)。  python read_pc_setting.py <設定DB> <キー>"""
import sqlite3
import sys

c = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
row = c.execute("SELECT value FROM pc_settings WHERE key = ?", (sys.argv[2],)).fetchone()
print(row[0] if row else "")
