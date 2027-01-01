//! ツール管理マスタへの書き込み (Python 版 `tool_master.ensure`・`write_catalog`・`portable` と同じ)。
//! ［設定］の［保存］で、ツール (この並び) と PC の行を **1回で** 書く。
//! Rust 版は tools 表に `contract`・`launch_mode` の列を足す (Python 版は列の名前で読むので影響しない。
//! Python 版の保存は、知っている列だけを UPDATE するので、足した列は消えない)。

use std::collections::BTreeSet;
use std::path::Path;

use rusqlite::{params, Connection};

use crate::fleet;
use crate::master::{MasterPc, MasterTool};
use crate::{Error, Result};

pub const SCHEMA_VERSION: &str = "3";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS tools (
    tool_no       INTEGER PRIMARY KEY AUTOINCREMENT,
    name          TEXT NOT NULL DEFAULT '',
    start_command TEXT NOT NULL DEFAULT '',
    order_no      INTEGER NOT NULL DEFAULT 0,
    note          TEXT NOT NULL DEFAULT '',
    updated_at    TEXT NOT NULL DEFAULT '',
    updated_by    TEXT NOT NULL DEFAULT '',
    app_id        TEXT NOT NULL DEFAULT '',
    start_args    TEXT,
    port          INTEGER,
    stop_method   TEXT NOT NULL DEFAULT '',
    ui_mode       TEXT
);
CREATE TABLE IF NOT EXISTS pcs (
    pc_no      INTEGER PRIMARY KEY AUTOINCREMENT,
    login_id   TEXT NOT NULL DEFAULT '',
    pc_name    TEXT NOT NULL DEFAULT '',
    enabled    INTEGER NOT NULL DEFAULT 1,
    note       TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL DEFAULT '',
    updated_by TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS maintenance (
    app_id        TEXT PRIMARY KEY,
    name          TEXT NOT NULL DEFAULT '',
    started_at    TEXT NOT NULL DEFAULT '',
    started_by    TEXT NOT NULL DEFAULT '',
    note          TEXT NOT NULL DEFAULT '',
    start_command TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS pc_reports (
    app_id     TEXT NOT NULL,
    login_id   TEXT NOT NULL DEFAULT '',
    pc_name    TEXT NOT NULL DEFAULT '',
    state      TEXT NOT NULL DEFAULT '',
    message    TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (app_id, login_id, pc_name)
);
CREATE TABLE IF NOT EXISTS force_requests (
    app_id       TEXT NOT NULL,
    login_id     TEXT NOT NULL DEFAULT '',
    pc_name      TEXT NOT NULL DEFAULT '',
    requested_at TEXT NOT NULL DEFAULT '',
    requested_by TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (app_id, login_id, pc_name)
);
CREATE TABLE IF NOT EXISTS pc_tools (
    pc_no   INTEGER NOT NULL REFERENCES pcs(pc_no) ON DELETE CASCADE,
    tool_no INTEGER NOT NULL REFERENCES tools(tool_no) ON DELETE CASCADE,
    PRIMARY KEY (pc_no, tool_no)
);";

const TOOL_COLUMNS: [(&str, &str); 8] = [
    ("app_id", "TEXT NOT NULL DEFAULT ''"),
    ("start_args", "TEXT"),
    ("port", "INTEGER"),
    ("stop_method", "TEXT NOT NULL DEFAULT ''"),
    ("ui_mode", "TEXT"),
    // Rust 版が足す列。既定は legacy (登録済みのツールは旧方式のまま)
    ("contract", "TEXT NOT NULL DEFAULT 'legacy'"),
    ("launch_mode", "TEXT NOT NULL DEFAULT ''"),
    ("v1", "TEXT NOT NULL DEFAULT ''"),
];

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn open(path: &Path) -> Result<Connection> {
    let c = Connection::open(path)?;
    c.busy_timeout(fleet::LOCK_TIMEOUT)?;
    c.execute_batch("PRAGMA foreign_keys = ON")?;
    Ok(c)
}

/// マスタが無ければ作る (中身は空)。あれば表と列の不足だけ足す。作ったら真
pub fn ensure(path: &Path) -> Result<bool> {
    let created = !path.exists();
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| Error::Invalid(format!("ツール管理マスタのフォルダーを作れません: {} ({e})", d.display())))?;
    }
    let c = open(path)?;
    c.execute_batch(SCHEMA)?;
    let cols = |t: &str| -> Result<BTreeSet<String>> {
        let mut s = c.prepare(&format!("PRAGMA table_info({t})"))?;
        let v = s.query_map([], |r| r.get::<_, String>(1))?.collect::<rusqlite::Result<BTreeSet<_>>>()?;
        Ok(v)
    };
    let have = cols("tools")?;
    for (n, kind) in TOOL_COLUMNS {
        if !have.contains(n) {
            c.execute_batch(&format!("ALTER TABLE tools ADD COLUMN {n} {kind}"))?;
        }
    }
    if !cols("maintenance")?.contains("start_command") {
        c.execute_batch("ALTER TABLE maintenance ADD COLUMN start_command TEXT NOT NULL DEFAULT ''")?;
    }
    c.execute("INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', ?)", [SCHEMA_VERSION])?;
    let (login, pc) = fleet::this_pc();
    for (k, v) in [("created_at", now()), ("created_on", pc), ("created_by", login)] {
        c.execute("INSERT OR IGNORE INTO meta(key, value) VALUES(?, ?)", [k, &v])?;
    }
    Ok(created)
}

/// マスタに書く形: デスクトップ・ユーザーのフォルダーの中なら %DESKTOP% などにする (`;` 区切りはそれぞれ)
pub fn portable(text: &str) -> String {
    let desktop = crate::desktop_dir();
    let profile = crate::profile_dir();
    text.split([';', '\n']).map(|p| p.trim().trim_matches('"')).filter(|p| !p.is_empty()).map(|part| {
        if part.contains('%') {
            return part.to_string();
        }
        for (token, base) in [("%DESKTOP%", &desktop), ("%USERPROFILE%", &profile)] {
            if let Some(rest) = inside(part, base) {
                let sep = std::path::MAIN_SEPARATOR.to_string();
                return format!("{token}{sep}{}", rest.replace(['/', '\\'], &sep));
            }
        }
        part.to_string()
    }).collect::<Vec<_>>().join(";")
}

fn inside(path: &str, base: &str) -> Option<String> {
    if base.is_empty() {
        return None;
    }
    let n = |s: &str| s.replace('\\', "/").trim_end_matches('/').to_lowercase();
    let (full, root) = (n(path), n(base));
    if full.len() > root.len() && full.starts_with(&root) && full.as_bytes()[root.len()] == b'/' {
        Some(path.replace('\\', "/")[root.len() + 1..].to_string())
    } else {
        None
    }
}

fn check_duplicates(pcs: &[MasterPc]) -> Result<()> {
    let mut seen: Vec<((String, String), &MasterPc)> = Vec::new();
    for pc in pcs {
        let key = (pc.login_id.trim().to_lowercase(), pc.pc_name.trim().to_lowercase());
        if let Some((_, first)) = seen.iter().find(|(k, _)| *k == key) {
            let who = [pc.login_id.trim(), pc.pc_name.trim()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" / ");
            let who = if who.is_empty() { "(どちらも空欄)".into() } else { who };
            let where_ = if first.pc_no != 0 { format!("管理番号 {}", first.pc_no) } else { "新しい行".into() };
            return Err(Error::Invalid(format!("同じログインID・PC名の行が2つあります: {who} ({where_} と重なります)")));
        }
        seen.push((key, pc));
    }
    Ok(())
}

fn write_tool(c: &Connection, t: &MasterTool, order_no: i64) -> Result<i64> {
    let user = fleet::this_pc().0;
    let contract = if t.contract.trim().is_empty() { "legacy" } else { t.contract.trim() };
    let exists = t.tool_no != 0 && c.query_row("SELECT 1 FROM tools WHERE tool_no = ?", [t.tool_no], |_| Ok(())).is_ok();
    if exists {
        c.execute(
            "UPDATE tools SET name = ?, start_command = ?, note = ?, app_id = ?, start_args = ?, port = ?, stop_method = ?, ui_mode = ?,
                              updated_at = ?, updated_by = ?, order_no = ?, contract = ?, launch_mode = ? WHERE tool_no = ?",
            params![t.name.trim(), t.start_command.trim(), t.note.trim(), t.app_id.trim(), t.start_args, t.port, t.stop_method.trim(),
                    t.ui_mode, now(), user, order_no, contract, t.launch_mode.trim(), t.tool_no],
        )?;
        return Ok(t.tool_no);
    }
    c.execute(
        "INSERT INTO tools(name, start_command, note, app_id, start_args, port, stop_method, ui_mode, updated_at, updated_by, order_no, contract, launch_mode)
         VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![t.name.trim(), t.start_command.trim(), t.note.trim(), t.app_id.trim(), t.start_args, t.port, t.stop_method.trim(),
                t.ui_mode, now(), user, order_no, contract, t.launch_mode.trim()],
    )?;
    Ok(c.last_insert_rowid())
}

/// 全部の PC に広げる / 取り消す (`v1` の列だけを書く。起動ファイルなどほかの列は変えない)
pub fn write_spread(path: &Path, tool_no: i64, v1: &str) -> Result<()> {
    if !path.is_file() {
        return Err(Error::Invalid(format!("ツール管理マスタがありません: {}", path.display())));
    }
    ensure(path)?;
    let n = open(path)?.execute("UPDATE tools SET v1 = ?, updated_at = ?, updated_by = ? WHERE tool_no = ?", params![v1, now(), fleet::this_pc().0, tool_no])?;
    if n != 1 {
        return Err(Error::Invalid("マスタのツールの行が見つかりません".into()));
    }
    Ok(())
}

/// ［設定］の［保存］。Python 版 `write_catalog` と同じ決まり:
/// * `pcs` の `tool_nos` は、正の数ならマスタの番号、負の数 `-(i+1)` なら `tools[i]` (まだ番号の無い新しいツール)
/// * `known_tools` (画面を開いたときにあったツール) に無い、ほかの PC が足したツールとの結びつきは残す
/// * 同じログインID・PC 名の行が2つになるときは何も書かない
/// * 消したツールの更新中の印も外す
pub fn write_catalog(
    path: &Path,
    tools: &[MasterTool],
    deleted_tools: &[i64],
    pcs: &[MasterPc],
    deleted_pcs: &[i64],
    known_tools: &[i64],
) -> Result<Vec<i64>> {
    ensure(path)?;
    let mut c = open(path)?;
    let tx = c.transaction()?;
    let edited: BTreeSet<i64> = pcs.iter().filter(|p| p.pc_no != 0).map(|p| p.pc_no).collect();
    let mut all: Vec<MasterPc> = {
        let mut s = tx.prepare("SELECT pc_no, login_id, pc_name FROM pcs")?;
        let v = s.query_map([], |r| Ok(MasterPc { pc_no: r.get(0)?, login_id: r.get(1)?, pc_name: r.get(2)?, ..Default::default() }))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        v.into_iter().filter(|p| !edited.contains(&p.pc_no) && !deleted_pcs.contains(&p.pc_no)).collect()
    };
    all.extend(pcs.iter().cloned());
    check_duplicates(&all)?;
    let mut numbers = Vec::new();
    for (i, t) in tools.iter().enumerate() {
        numbers.push(write_tool(&tx, t, (i as i64 + 1) * 10)?);
    }
    for no in deleted_tools {
        let gone: Option<String> = tx.query_row("SELECT app_id FROM tools WHERE tool_no = ?", [no], |r| r.get(0)).ok();
        if let Some(app) = gone.filter(|a| !a.is_empty()) {
            for t in ["maintenance", "pc_reports", "force_requests"] {
                tx.execute(&format!("DELETE FROM {t} WHERE app_id = ?"), [&app])?;
            }
        }
        tx.execute("DELETE FROM pc_tools WHERE tool_no = ?", [no])?;
        tx.execute("DELETE FROM tools WHERE tool_no = ?", [no])?;
    }
    for no in deleted_pcs {
        tx.execute("DELETE FROM pc_tools WHERE pc_no = ?", [no])?;
        tx.execute("DELETE FROM pcs WHERE pc_no = ?", [no])?;
    }
    let known: BTreeSet<i64> = known_tools.iter().chain(numbers.iter()).cloned().collect();
    let existing: BTreeSet<i64> = {
        let mut s = tx.prepare("SELECT tool_no FROM tools")?;
        let v = s.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<BTreeSet<i64>>>()?;
        v
    };
    let user = fleet::this_pc().0;
    for pc in pcs {
        let enabled = if pc.enabled { 1 } else { 0 };
        let number = if pc.pc_no != 0 && tx.query_row("SELECT 1 FROM pcs WHERE pc_no = ?", [pc.pc_no], |_| Ok(())).is_ok() {
            tx.execute("UPDATE pcs SET login_id = ?, pc_name = ?, enabled = ?, note = ?, updated_at = ?, updated_by = ? WHERE pc_no = ?",
                       params![pc.login_id.trim(), pc.pc_name.trim(), enabled, pc.note.trim(), now(), user, pc.pc_no])?;
            pc.pc_no
        } else {
            tx.execute("INSERT INTO pcs(login_id, pc_name, enabled, note, updated_at, updated_by) VALUES(?, ?, ?, ?, ?, ?)",
                       params![pc.login_id.trim(), pc.pc_name.trim(), enabled, pc.note.trim(), now(), user])?;
            tx.last_insert_rowid()
        };
        let linked: Vec<i64> = {
            let mut s = tx.prepare("SELECT tool_no FROM pc_tools WHERE pc_no = ?")?;
            let v = s.query_map([number], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
            v
        };
        for t in linked.into_iter().filter(|t| known.contains(t)) {
            tx.execute("DELETE FROM pc_tools WHERE pc_no = ? AND tool_no = ?", [number, t])?;
        }
        let mut seen = BTreeSet::new();
        for r in &pc.tool_nos {
            if !seen.insert(*r) {
                continue;
            }
            let no = if *r < 0 { numbers.get((-r - 1) as usize).copied().unwrap_or(0) } else { *r };
            if existing.contains(&no) {
                tx.execute("INSERT OR IGNORE INTO pc_tools(pc_no, tool_no) VALUES(?, ?)", [number, no])?;
            }
        }
    }
    tx.commit()?;
    Ok(numbers)
}
