//! C6: 更新のため全 PC で止める印 (ツール管理マスタの maintenance・pc_reports・force_requests)。
//! Python 版 `launcher/tool_master.py` (1.8.8〜1.8.15) と**同じ表・同じ形**で読み書きする
//! (新旧のランチャーが混ざっていても、同じ印で止まり、返事を読み合える)。
//!
//! * 印を付ける: maintenance に1行 (付けた時刻はマイクロ秒まで)。前の返事・強制終了の依頼は消す
//! * 印を外す: アプリIDが同じもの、または**起動ファイルの道**が同じものを全部外す (1.8.15 の直し)
//! * ランチャー自身の更新の印は `__launcher__`
//! * 返事 (pc_reports) と強制終了の依頼 (force_requests) は、ログインID と PC 名で分ける

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use crate::master::MasterTool;
use crate::{Error, Result};

pub const LAUNCHER_MARK: &str = "__launcher__";
pub const CLOSED: &str = "closed";
pub const STOPPED: &str = "stopped";
pub const NOT_RUNNING: &str = "not_running";
pub const BUSY: &str = "busy";
pub const FAILED: &str = "failed";
pub const WAITING: &str = "waiting";
/// Python 版 LOCK_TIMEOUT_SEC と同じ
pub const LOCK_TIMEOUT: Duration = Duration::from_secs(5);

const TABLES: &str = "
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
);";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mark {
    pub app_id: String,
    pub name: String,
    pub started_at: String,
    pub started_by: String,
    pub note: String,
    pub start_command: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub app_id: String,
    pub login_id: String,
    pub pc_name: String,
    pub state: String,
    pub message: String,
    pub updated_at: String,
}

/// この端末の (ログインID, PC 名)。Python 版 `this_pc` と同じ: USERNAME と COMPUTERNAME
pub fn this_pc() -> (String, String) {
    let login = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default();
    let pc = std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| {
        std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()).unwrap_or_default()
    });
    (login, pc)
}

/// 比べるための道 (Python 版 `paths.normalize`)
pub fn normalize(path: &str) -> String {
    path.trim().trim_matches('"').replace('\\', "/").trim_end_matches('/').to_lowercase()
}

fn open(path: &Path) -> Result<Connection> {
    if !path.is_file() {
        return Err(Error::Invalid(format!("ツール管理マスタがありません: {}", path.display())));
    }
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    c.busy_timeout(LOCK_TIMEOUT)?;
    Ok(c)
}

fn open_read(path: &Path) -> Result<Connection> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.busy_timeout(LOCK_TIMEOUT)?;
    Ok(c)
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// 印を付ける (前の返事・依頼は消す)。マスタは**あるものだけ**使う (作らない)。表が無ければ足す
pub fn begin(path: &Path, app_id: &str, name: &str, note: &str, start_command: &str) -> Result<()> {
    let mut c = open(path)?;
    let (login, pc) = this_pc();
    let t = chrono::Local::now();
    let stamp = format!("{}.{:06}", t.format("%Y-%m-%d %H:%M:%S"), t.timestamp_subsec_micros());
    let tx = c.transaction()?;
    tx.execute_batch(TABLES)?;
    tx.execute(
        "INSERT OR REPLACE INTO maintenance(app_id, name, started_at, started_by, note, start_command) VALUES(?, ?, ?, ?, ?, ?)",
        params![app_id, name, stamp, format!("{login} / {pc}"), note, start_command.trim()],
    )?;
    tx.execute("DELETE FROM pc_reports WHERE app_id = ?", [app_id])?;
    tx.execute("DELETE FROM force_requests WHERE app_id = ?", [app_id])?;
    tx.commit()?;
    Ok(())
}

/// 印を全部読む (アプリID → 印)。**読むだけ**。マスタが無い・表が無い (前の版のマスタ) なら空
pub fn under_maintenance(path: &Path) -> Result<BTreeMap<String, Mark>> {
    if !path.is_file() {
        return Ok(BTreeMap::new());
    }
    let c = open_read(path)?;
    let mut stmt = match c.prepare("SELECT * FROM maintenance") {
        Ok(s) => s,
        Err(e) if e.to_string().contains("no such table") => return Ok(BTreeMap::new()),
        Err(e) => return Err(e.into()),
    };
    let names: Vec<String> = stmt.column_names().into_iter().map(str::to_string).collect();
    let has_start = names.iter().any(|n| n == "start_command");
    let rows = stmt.query_map([], |r| {
        Ok(Mark {
            app_id: r.get("app_id")?,
            name: r.get("name")?,
            started_at: r.get("started_at")?,
            started_by: r.get("started_by")?,
            note: r.get("note")?,
            start_command: if has_start { r.get("start_command")? } else { String::new() },
        })
    })?;
    let mut out = BTreeMap::new();
    for m in rows {
        let m = m?;
        out.insert(m.app_id.clone(), m);
    }
    Ok(out)
}

/// `marks` のうち、そのツールの印 (アプリIDが同じ、または起動ファイルの道が同じ)。ランチャーの印は入れない
pub fn marks_for(marks: &BTreeMap<String, Mark>, app_id: &str, start_command: &str) -> BTreeMap<String, Mark> {
    let set = |cmd: &str| -> std::collections::BTreeSet<String> {
        MasterTool { start_command: cmd.into(), ..Default::default() }.candidates().iter().map(|c| normalize(c)).collect()
    };
    let starts = if start_command.trim().is_empty() { Default::default() } else { set(start_command) };
    marks.iter().filter(|(k, m)| {
        if k.as_str() == app_id {
            return true;
        }
        if k.as_str() == LAUNCHER_MARK || starts.is_empty() || m.start_command.trim().is_empty() {
            return false;
        }
        !set(&m.start_command).is_disjoint(&starts)
    }).map(|(k, m)| (k.clone(), m.clone())).collect()
}

/// 印を外す (返事・依頼も片付ける)。外した印の数。外し残しがあれば失敗にする
pub fn end(path: &Path, app_id: &str, start_command: &str) -> Result<usize> {
    let mut targets: Vec<String> = marks_for(&under_maintenance(path)?, app_id, start_command).into_keys().collect();
    if !targets.iter().any(|t| t == app_id) {
        targets.push(app_id.into());
    }
    let mut c = open(path)?;
    let tx = c.transaction()?;
    tx.execute_batch(TABLES)?;
    let mut removed = 0;
    for t in &targets {
        removed += tx.execute("DELETE FROM maintenance WHERE app_id = ?", [t])?;
        tx.execute("DELETE FROM pc_reports WHERE app_id = ?", [t])?;
        tx.execute("DELETE FROM force_requests WHERE app_id = ?", [t])?;
    }
    tx.commit()?;
    let left = marks_for(&under_maintenance(path)?, app_id, start_command);
    if !left.is_empty() {
        return Err(Error::Invalid(format!("更新中の印が外れませんでした: {}", left.keys().cloned().collect::<Vec<_>>().join("、"))));
    }
    Ok(removed)
}

/// この PC の返事を書く (message は 300 文字まで。Python 版と同じ)
pub fn report(path: &Path, app_id: &str, state: &str, message: &str) -> Result<()> {
    let (login, pc) = this_pc();
    let c = open(path)?;
    c.execute_batch(TABLES)?;
    let msg: String = message.chars().take(300).collect();
    c.execute(
        "INSERT OR REPLACE INTO pc_reports(app_id, login_id, pc_name, state, message, updated_at) VALUES(?, ?, ?, ?, ?, ?)",
        params![app_id, login, pc, state, msg, now()],
    )?;
    Ok(())
}

fn report_of(r: &rusqlite::Row) -> rusqlite::Result<Report> {
    Ok(Report { app_id: r.get("app_id")?, login_id: r.get("login_id")?, pc_name: r.get("pc_name")?,
                state: r.get("state")?, message: r.get("message")?, updated_at: r.get("updated_at")? })
}

pub fn my_report(path: &Path, app_id: &str) -> Result<Option<Report>> {
    let (login, pc) = this_pc();
    let c = open_read(path)?;
    Ok(c.query_row("SELECT * FROM pc_reports WHERE app_id = ? AND login_id = ? AND pc_name = ?", params![app_id, login, pc], report_of).optional()?)
}

pub fn reports(path: &Path, app_id: &str) -> Result<Vec<Report>> {
    let c = open_read(path)?;
    let mut s = c.prepare("SELECT * FROM pc_reports WHERE app_id = ? ORDER BY pc_name, login_id")?;
    let rows = s.query_map([app_id], report_of)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// その PC に強制終了を頼む
pub fn request_force(path: &Path, app_id: &str, login_id: &str, pc_name: &str) -> Result<()> {
    let (me_login, me_pc) = this_pc();
    let c = open(path)?;
    c.execute_batch(TABLES)?;
    c.execute(
        "INSERT OR REPLACE INTO force_requests(app_id, login_id, pc_name, requested_at, requested_by) VALUES(?, ?, ?, ?, ?)",
        params![app_id, login_id, pc_name, now(), format!("{me_login} / {me_pc}")],
    )?;
    Ok(())
}

/// この PC への強制終了の依頼があれば、受け取って (消して) 真
pub fn take_force_request(path: &Path, app_id: &str) -> Result<bool> {
    let (login, pc) = this_pc();
    let mut c = open(path)?;
    let tx = c.transaction()?;
    let n = tx.execute("DELETE FROM force_requests WHERE app_id = ? AND login_id = ? AND pc_name = ?", params![app_id, login, pc])?;
    tx.commit()?;
    Ok(n > 0)
}

/// 待ち番が見る: ランチャーの更新の印があるか。Some(true) ある / Some(false) 無い / None 読めない
pub fn launcher_marked(path: &Path) -> Option<bool> {
    if !path.is_file() {
        return None;
    }
    let c = open_read(path).ok()?;
    match c.query_row("SELECT 1 FROM maintenance WHERE app_id = ?", [LAUNCHER_MARK], |_| Ok(())).optional() {
        Ok(found) => Some(found.is_some()),
        Err(e) if e.to_string().contains("no such table") => Some(false),
        Err(_) => None,
    }
}
