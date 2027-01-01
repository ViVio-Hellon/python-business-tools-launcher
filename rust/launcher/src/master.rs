//! ツール管理マスタ (共有フォルダーの `launcher_ツール管理マスタ.sqlite3`、schema 3) を**読む**。
//!
//! C1 では読むだけ (`SQLITE_OPEN_READ_ONLY` で開くので、試験でも本番でも書き換えない)。
//! 書く (［設定］の保存・更新の印) のは C6。Python 版 `launcher/tool_master.py` と同じ決まり:
//! * この端末の行: 有効で、ログインID・PC 名が合う行 (空欄は「どれでも」)。合い方の強い順
//!   (両方 > PC 名だけ > ログインIDだけ > どちらも空欄)、同じなら番号の小さい順
//! * 起動ファイルは `;` か改行で区切って複数書ける。`%DESKTOP%`・`%USERPROFILE%`・環境変数を展開する

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::Result;

pub const FILE_NAME: &str = "launcher_ツール管理マスタ.sqlite3";
pub const FILE_SUFFIXES: [&str; 3] = [".sqlite3", ".sqlite", ".db"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MasterTool {
    pub tool_no: i64,
    pub name: String,
    pub start_command: String,
    pub order_no: i64,
    pub note: String,
    pub app_id: String,
    pub start_args: Option<String>,
    pub port: Option<i64>,
    pub stop_method: String,
    pub ui_mode: Option<String>,
    /// Rust 版が足す列 (Python 版は読まない・消さない)。"legacy" / "1"。空は legacy
    pub contract: String,
    /// 契約 v1 の使うモード ("desktop" / "browser")
    pub launch_mode: String,
    /// 全部の PC に広げた新しい版 (`swaps::Spread` の JSON)。新しいランチャーだけが読む。空なら広げていない
    pub v1: String,
}

impl MasterTool {
    pub fn candidates(&self) -> Vec<String> {
        self.start_command
            .split([';', '\n'])
            .map(|p| expand_tokens(p.trim().trim_matches('"')))
            .filter(|s| !s.is_empty())
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MasterPc {
    pub pc_no: i64,
    pub login_id: String,
    pub pc_name: String,
    pub enabled: bool,
    pub note: String,
    pub tool_nos: Vec<i64>,
}

impl MasterPc {
    pub fn matches(&self, login_id: &str, pc_name: &str) -> bool {
        fits(&self.login_id, login_id) && fits(&self.pc_name, pc_name)
    }
    pub fn rank(&self) -> i32 {
        (if self.pc_name.trim().is_empty() { 0 } else { 2 })
            + (if self.login_id.trim().is_empty() { 0 } else { 1 })
    }
}

fn fits(written: &str, actual: &str) -> bool {
    let w = written.trim();
    w.is_empty() || w.to_lowercase() == actual.trim().to_lowercase()
}

#[derive(Debug, Clone, Default)]
pub struct Maintenance {
    pub app_id: String,
    pub name: String,
    pub started_at: String,
    pub started_by: String,
    pub start_command: String,
}

#[derive(Debug, Clone, Default)]
pub struct Master {
    pub path: PathBuf,
    pub tools: Vec<MasterTool>,
    pub pcs: Vec<MasterPc>,
    pub maintenance: Vec<Maintenance>,
}

impl Master {
    pub fn row_for(&self, login_id: &str, pc_name: &str) -> Option<&MasterPc> {
        let mut rows: Vec<&MasterPc> =
            self.pcs.iter().filter(|p| p.enabled && p.matches(login_id, pc_name)).collect();
        rows.sort_by_key(|p| (-p.rank(), p.pc_no));
        rows.into_iter().next()
    }
    pub fn tools_of(&self, pc: &MasterPc) -> Vec<&MasterTool> {
        self.tools.iter().filter(|t| pc.tool_nos.contains(&t.tool_no)).collect()
    }
}

/// 指定された場所 (フォルダーかファイル) から、マスタのファイルの道 (Python 版 `path_for`)
pub fn path_for(text: &str, home: &Path) -> PathBuf {
    let expanded = crate::expand_env(text.trim().trim_matches('"'));
    let mut path = PathBuf::from(&expanded);
    if !(path.is_absolute() || crate::looks_absolute(&expanded)) {
        path = home.join(path);
    }
    let lower = expanded.to_lowercase();
    if FILE_SUFFIXES.iter().any(|s| lower.ends_with(s)) { path } else { path.join(FILE_NAME) }
}

/// 読むだけで開いて、全部読む
pub fn read(path: &Path) -> Result<Master> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let have = |table: &str| -> bool {
        conn.query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1", [table], |_| Ok(())).is_ok()
    };
    let mut master = Master { path: path.to_path_buf(), ..Default::default() };
    if have("tools") {
        let mut stmt = conn.prepare("SELECT * FROM tools ORDER BY order_no, tool_no")?;
        let names: Vec<String> = stmt.column_names().map(|s| s.to_string()).collect();
        let has = |n: &str| names.iter().any(|c| c == n);
        let (a, sa, p, sm, ui) = (has("app_id"), has("start_args"), has("port"), has("stop_method"), has("ui_mode"));
        let (ct, lm, v1) = (has("contract"), has("launch_mode"), has("v1"));
        master.tools = stmt
            .query_map([], |r| {
                Ok(MasterTool {
                    tool_no: r.get("tool_no")?,
                    name: r.get("name")?,
                    start_command: r.get("start_command")?,
                    order_no: r.get("order_no")?,
                    note: r.get("note")?,
                    app_id: if a { r.get("app_id")? } else { String::new() },
                    start_args: if sa { r.get("start_args")? } else { None },
                    port: if p { r.get("port")? } else { None },
                    stop_method: if sm { r.get("stop_method")? } else { String::new() },
                    ui_mode: if ui { r.get("ui_mode")? } else { None },
                    contract: if ct { r.get("contract")? } else { String::new() },
                    launch_mode: if lm { r.get("launch_mode")? } else { String::new() },
                    v1: if v1 { r.get("v1")? } else { String::new() },
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
    }
    let mut links: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    if have("pc_tools") {
        let mut stmt = conn.prepare("SELECT pc_no, tool_no FROM pc_tools")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            let (pc, tool) = row?;
            links.entry(pc).or_default().push(tool);
        }
    }
    if have("pcs") {
        let mut stmt = conn.prepare("SELECT * FROM pcs ORDER BY pc_no")?;
        master.pcs = stmt
            .query_map([], |r| {
                let pc_no: i64 = r.get("pc_no")?;
                Ok(MasterPc {
                    pc_no,
                    login_id: r.get("login_id")?,
                    pc_name: r.get("pc_name")?,
                    enabled: r.get::<_, i64>("enabled")? != 0,
                    note: r.get("note")?,
                    tool_nos: links.get(&pc_no).cloned().unwrap_or_default(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
    }
    if have("maintenance") {
        let mut stmt = conn.prepare("SELECT * FROM maintenance")?;
        let has_start = stmt.column_names().any(|c| c == "start_command");
        master.maintenance = stmt
            .query_map([], |r| {
                Ok(Maintenance {
                    app_id: r.get("app_id")?,
                    name: r.get("name")?,
                    started_at: r.get("started_at")?,
                    started_by: r.get("started_by")?,
                    start_command: if has_start { r.get("start_command")? } else { String::new() },
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
    }
    Ok(master)
}

/// `%DESKTOP%`・`%USERPROFILE%` (大文字小文字を問わない) と環境変数を展開する
pub fn expand_tokens(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            let upper = name.to_uppercase();
            if upper == "DESKTOP" {
                out.push_str(&crate::desktop_dir());
                rest = &after[end + 1..];
                continue;
            }
            if upper == "USERPROFILE" {
                out.push_str(&crate::profile_dir());
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push('%');
        rest = after;
    }
    out.push_str(rest);
    crate::expand_env(&out)
}
