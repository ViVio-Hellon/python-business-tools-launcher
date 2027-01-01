//! 設定DB (`%LOCALAPPDATA%\BusinessToolsLauncher\data\launcher.db`)。
//!
//! **Python 版と同じファイルを、同じ形のまま読み書きする** (段階B §4)。
//! * 表の定義は Python 版 `tool_registry._SCHEMA` と同じ。列は**名前で**読む
//! * Rust 版が足す列 (`contract`・`launch_mode`・`desktop_path`・`browser_path`) は**足すだけ**。
//!   旧版は知らない列を読み飛ばし、保存では挙げた列だけ更新するので値は消えない
//! * `schema_version` は 2 のまま (旧版が起動のたびに 2 に書き戻すので、版番号に頼らない)
//! * 保存の前の写しは Python 版と同じ `backup\launcher_YYYYmmdd_HHMMSS.db`、最新 10 個

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags, Row};

use crate::distribution::DistItem;
use crate::placement::Placement;
use crate::{now_text, Error, Result};

/// Python 版 `tool_registry._SCHEMA` と同じ (変えない)
pub const PYTHON_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS tools (
    app_id              TEXT PRIMARY KEY,
    display_name        TEXT NOT NULL,
    order_no            INTEGER NOT NULL DEFAULT 0,
    repository          TEXT NOT NULL DEFAULT '',
    start_command       TEXT NOT NULL DEFAULT '',
    start_args          TEXT NOT NULL DEFAULT '',
    stop_command        TEXT NOT NULL DEFAULT '',
    work_dir            TEXT NOT NULL DEFAULT '',
    port                INTEGER NOT NULL DEFAULT 0,
    health_path         TEXT NOT NULL DEFAULT '/api/health',
    health_url_override TEXT NOT NULL DEFAULT '',
    stop_method         TEXT NOT NULL DEFAULT 'auto',
    enabled             INTEGER NOT NULL DEFAULT 1,
    updated_at          TEXT NOT NULL DEFAULT '',
    ui_mode             TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS pc_settings (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS schema_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS seeded_tools (
    app_id    TEXT PRIMARY KEY,
    seeded_at TEXT NOT NULL DEFAULT ''
);
"#;

/// Python 版の `SCHEMA_VERSION` (上げない)
pub const PYTHON_SCHEMA_VERSION: &str = "2";

/// Rust 版が足す列 (旧版から見ると知らない列。読み飛ばされる)
pub const RUST_COLUMNS: [(&str, &str); 5] = [
    ("contract", "TEXT NOT NULL DEFAULT 'legacy'"),
    ("launch_mode", "TEXT NOT NULL DEFAULT ''"),
    ("desktop_path", "TEXT NOT NULL DEFAULT ''"),
    ("browser_path", "TEXT NOT NULL DEFAULT ''"),
    // 2.0.0-alpha.2 で足した列
    ("contract_app_id", "TEXT NOT NULL DEFAULT ''"),
];

pub const KEEP_BACKUPS: usize = 10;
pub const STOP_METHODS: [&str; 5] = ["auto", "stop_bat", "shutdown_api", "close_window", "pid"];
pub const UI_MODES: [&str; 3] = ["", "browser", "app"];

/// 契約の版 (連携契約 v1 §2)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contract {
    Legacy,
    V1,
}

impl Contract {
    pub fn parse(text: &str) -> Self {
        if text.trim() == "1" { Contract::V1 } else { Contract::Legacy }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Contract::Legacy => "legacy",
            Contract::V1 => "1",
        }
    }
}

/// 1つのツールの登録 (Python 版 `Tool` ＋ Rust 版の列)
#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub app_id: String,
    pub display_name: String,
    pub order_no: i64,
    pub repository: String,
    pub start_command: String,
    pub start_args: String,
    pub stop_command: String,
    pub work_dir: String,
    /// legacy の行だけに使う (契約 v1 の行は 0。指示1「固定ポートは legacy の行にだけ」)
    pub port: i64,
    pub health_path: String,
    pub health_url_override: String,
    pub stop_method: String,
    pub enabled: bool,
    pub updated_at: String,
    pub ui_mode: String,
    pub contract: Contract,
    /// 契約 v1: `desktop` / `browser` (legacy は空)
    pub launch_mode: String,
    pub desktop_path: String,
    pub browser_path: String,
    /// 契約 v1 でやりとりする app_id が登録の app_id と違うときだけ入れる (旧版がフォルダー名から作った app_id のツール)
    pub contract_app_id: String,
}

impl Tool {
    pub fn new(app_id: &str, display_name: &str) -> Self {
        Self {
            app_id: app_id.into(),
            display_name: display_name.into(),
            order_no: 0,
            repository: String::new(),
            start_command: String::new(),
            start_args: String::new(),
            stop_command: String::new(),
            work_dir: String::new(),
            port: 0,
            health_path: "/api/health".into(),
            health_url_override: String::new(),
            stop_method: "auto".into(),
            enabled: true,
            updated_at: String::new(),
            ui_mode: String::new(),
            contract: Contract::Legacy,
            launch_mode: String::new(),
            desktop_path: String::new(),
            browser_path: String::new(),
            contract_app_id: String::new(),
        }
    }

    fn from_row(row: &Row, have_rust_columns: bool) -> rusqlite::Result<Self> {
        let text = |name: &str| -> rusqlite::Result<String> { row.get::<_, String>(name) };
        let mut tool = Tool {
            app_id: text("app_id")?,
            display_name: text("display_name")?,
            order_no: row.get("order_no")?,
            repository: text("repository")?,
            start_command: text("start_command")?,
            start_args: text("start_args")?,
            stop_command: text("stop_command")?,
            work_dir: text("work_dir")?,
            port: row.get("port")?,
            health_path: text("health_path")?,
            health_url_override: text("health_url_override")?,
            stop_method: text("stop_method")?,
            enabled: row.get::<_, i64>("enabled")? != 0,
            updated_at: text("updated_at")?,
            ui_mode: text("ui_mode")?,
            ..Tool::new("", "")
        };
        if have_rust_columns {
            tool.contract = Contract::parse(&text("contract")?);
            tool.launch_mode = text("launch_mode")?;
            tool.desktop_path = text("desktop_path")?;
            tool.browser_path = text("browser_path")?;
            tool.contract_app_id = text("contract_app_id").unwrap_or_default();
        }
        Ok(tool)
    }

    /// 登録の決まり (Python 版 `validate_app_id`・`validate_port`)
    pub fn validate(&self) -> Result<()> {
        validate_app_id(&self.app_id)?;
        if self.port != 0 && !(1..=65535).contains(&self.port) {
            return Err(Error::Invalid("ポート番号は 1〜65535 の範囲で指定してください".into()));
        }
        if self.contract == Contract::V1 && self.port != 0 {
            return Err(Error::Invalid(
                "契約 v1 のツールに固定ポートは設定しません (連携契約 v1 §4)".into(),
            ));
        }
        if !STOP_METHODS.contains(&self.stop_method.as_str()) {
            return Err(Error::Invalid(format!("止め方が分かりません: {}", self.stop_method)));
        }
        Ok(())
    }
}

pub fn validate_app_id(app_id: &str) -> Result<()> {
    let text = app_id.trim();
    if text.is_empty() {
        return Err(Error::Invalid("アプリIDを入力してください".into()));
    }
    if text.chars().any(char::is_whitespace) {
        return Err(Error::Invalid("アプリIDに空白は使えません".into()));
    }
    Ok(())
}

/// 設定DB
pub struct Settings {
    path: PathBuf,
    conn: Connection,
    have_rust_columns: bool,
}

impl Settings {
    /// 開いて、表と列を整える (無い表・列だけ作る。既存の行には触らない)
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(PYTHON_SCHEMA)?;
        conn.execute(
            "INSERT OR IGNORE INTO schema_meta(key, value) VALUES('schema_version', ?1)",
            params![PYTHON_SCHEMA_VERSION],
        )?;
        add_missing_columns(&conn)?;
        Ok(Self { path: path.to_path_buf(), conn, have_rust_columns: true })
    }

    /// **読むだけ**で開く (表も列も足さない。旧版の DB をそのまま確かめるとき)
    pub fn open_read_only(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let have = columns_of(&conn, "tools")?;
        let have_rust_columns = RUST_COLUMNS[..4].iter().all(|(name, _)| have.contains(*name));
        Ok(Self { path: path.to_path_buf(), conn, have_rust_columns })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn all_tools(&self, include_disabled: bool) -> Result<Vec<Tool>> {
        let sql = if include_disabled {
            "SELECT * FROM tools ORDER BY order_no, app_id"
        } else {
            "SELECT * FROM tools WHERE enabled = 1 ORDER BY order_no, app_id"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rust = self.have_rust_columns;
        let rows = stmt.query_map([], |row| Tool::from_row(row, rust))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get(&self, app_id: &str) -> Result<Option<Tool>> {
        let mut stmt = self.conn.prepare("SELECT * FROM tools WHERE app_id = ?1")?;
        let rust = self.have_rust_columns;
        let mut rows = stmt.query_map(params![app_id], |row| Tool::from_row(row, rust))?;
        Ok(rows.next().transpose()?)
    }

    /// 1つのツールを書く。無ければ足す。**挙げた列だけ**更新する (旧版と同じ書き方)
    pub fn save(&self, tool: &Tool) -> Result<()> {
        tool.validate()?;
        self.conn.execute(
            "INSERT INTO tools
               (app_id, display_name, order_no, repository, start_command, start_args,
                stop_command, work_dir, port, health_path, health_url_override,
                stop_method, enabled, updated_at, ui_mode,
                contract, launch_mode, desktop_path, browser_path, contract_app_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                     ?16, ?17, ?18, ?19, ?20)
             ON CONFLICT(app_id) DO UPDATE SET
               display_name = excluded.display_name, order_no = excluded.order_no,
               repository = excluded.repository, start_command = excluded.start_command,
               start_args = excluded.start_args, stop_command = excluded.stop_command,
               work_dir = excluded.work_dir, port = excluded.port,
               health_path = excluded.health_path,
               health_url_override = excluded.health_url_override,
               stop_method = excluded.stop_method, enabled = excluded.enabled,
               updated_at = excluded.updated_at, ui_mode = excluded.ui_mode,
               contract = excluded.contract, launch_mode = excluded.launch_mode,
               desktop_path = excluded.desktop_path, browser_path = excluded.browser_path,
               contract_app_id = excluded.contract_app_id",
            params![
                tool.app_id.trim(), tool.display_name, tool.order_no, tool.repository,
                tool.start_command, tool.start_args, tool.stop_command, tool.work_dir,
                tool.port, tool.health_path, tool.health_url_override, tool.stop_method,
                tool.enabled as i64, now_text(), tool.ui_mode,
                tool.contract.as_str(), tool.launch_mode, tool.desktop_path, tool.browser_path, tool.contract_app_id,
            ],
        )?;
        Ok(())
    }

    pub fn delete(&self, app_id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM tools WHERE app_id = ?1", params![app_id])?;
        Ok(())
    }

    pub fn get_pc_setting(&self, key: &str) -> Result<String> {
        let mut stmt = self.conn.prepare("SELECT value FROM pc_settings WHERE key = ?1")?;
        let mut rows = stmt.query(params![key])?;
        Ok(match rows.next()? {
            Some(row) => row.get(0)?,
            None => String::new(),
        })
    }

    pub fn set_pc_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO pc_settings(key, value, updated_at) VALUES(?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now_text()],
        )?;
        Ok(())
    }

    pub fn schema_version(&self) -> Result<String> {
        Ok(self
            .conn
            .query_row("SELECT value FROM schema_meta WHERE key = 'schema_version'", [], |r| r.get(0))
            .unwrap_or_default())
    }

    /// 配布先フォルダから、**この端末にまだ無いツールだけ**入れる (Python 版 `_seed_missing`)。
    /// 一度入れたアプリIDは `seeded_tools` に記録し、この端末で消したツールを復活させない。
    /// 起動ファイルは、この端末に実在するときだけ入れる。戻り値は入れたアプリID。
    ///
    /// Python 版の「工場出荷のままの行を配布先フォルダにそろえる」は、製品の既定のツール
    /// 一覧 (`config/launcher.json` の `tools`) が空なので、何もしない (同じ結果になる)。
    /// この端末の設定を、配布先フォルダの内容で置き換える (配布先に無いツールと、この端末に無い起動ファイルはそのまま)。
    /// 置き換えたアプリIDを返す (Python 版 reload_from_distribution)
    pub fn reload_from_distribution(&self, items: &[DistItem], home: &Path) -> Result<Vec<String>> {
        let now = now_text();
        let mut done = Vec::new();
        for item in items {
            if validate_app_id(&item.app_id).is_err() {
                continue;
            }
            let exists = self.conn.query_row("SELECT 1 FROM tools WHERE app_id = ?1", params![item.app_id], |_| Ok(())).is_ok();
            if !exists {
                let name = item.display_name.clone().filter(|s| !s.is_empty()).unwrap_or(item.app_id.clone());
                self.conn.execute("INSERT INTO tools (app_id, display_name, updated_at) VALUES (?1, ?2, ?3)", params![item.app_id, name, now])?;
            }
            self.update_from_item(item, home, &now)?;
            done.push(item.app_id.clone());
        }
        Ok(done)
    }

    pub fn seed_from_distribution(&self, items: &[DistItem], home: &Path) -> Result<Vec<String>> {
        let seeded: HashSet<String> = {
            let mut stmt = self.conn.prepare("SELECT app_id FROM seeded_tools")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let now = now_text();
        let mut added = Vec::new();
        for item in items {
            if validate_app_id(&item.app_id).is_err() {
                continue;
            }
            let exists: bool = self
                .conn
                .query_row("SELECT 1 FROM tools WHERE app_id = ?1", params![item.app_id], |_| Ok(()))
                .is_ok();
            if !exists {
                if seeded.contains(&item.app_id) {
                    self.conn.execute(
                        "INSERT OR IGNORE INTO seeded_tools(app_id, seeded_at) VALUES(?1, ?2)",
                        params![item.app_id, now],
                    )?;
                    continue; // その端末で消した
                }
                let name = item.display_name.clone().filter(|s| !s.is_empty()).unwrap_or(item.app_id.clone());
                self.conn.execute(
                    "INSERT INTO tools (app_id, display_name, updated_at) VALUES (?1, ?2, ?3)",
                    params![item.app_id, name, now],
                )?;
                self.update_from_item(item, home, &now)?;
                added.push(item.app_id.clone());
            }
            self.conn.execute(
                "INSERT OR IGNORE INTO seeded_tools(app_id, seeded_at) VALUES(?1, ?2)",
                params![item.app_id, now],
            )?;
        }
        self.fill_blank_paths(items, home)?;
        Ok(added)
    }

    fn update_from_item(&self, item: &DistItem, home: &Path, now: &str) -> Result<()> {
        let mut sets: Vec<(&str, rusqlite::types::Value)> = Vec::new();
        use rusqlite::types::Value;
        if let Some(v) = item.display_name.as_ref().filter(|s| !s.is_empty()) {
            sets.push(("display_name", Value::Text(v.clone())));
        }
        if let Some(v) = &item.repository {
            sets.push(("repository", Value::Text(v.clone())));
        }
        if let Some(v) = &item.start_args {
            sets.push(("start_args", Value::Text(v.clone())));
        }
        if let Some(v) = item.health_path.as_ref().filter(|s| !s.is_empty()) {
            sets.push(("health_path", Value::Text(v.clone())));
        }
        if let Some(v) = item.ui_mode.as_ref().filter(|m| UI_MODES.contains(&m.as_str())) {
            sets.push(("ui_mode", Value::Text(v.clone())));
        }
        if let Some(v) = item.order_no {
            sets.push(("order_no", Value::Integer(v)));
        }
        if let Some(v) = item.port.filter(|p| *p == 0 || (1..=65535).contains(p)) {
            sets.push(("port", Value::Integer(v)));
        }
        if let Some(v) = item.stop_method.as_ref().filter(|m| STOP_METHODS.contains(&m.as_str())) {
            sets.push(("stop_method", Value::Text(v.clone())));
        }
        if let Some(v) = item.enabled {
            sets.push(("enabled", Value::Integer(v as i64)));
        }
        let start = configured_start_command(item, home);
        if !start.is_empty() {
            sets.push(("start_command", Value::Text(start)));
        }
        for (column, value) in sets {
            self.conn.execute(
                &format!("UPDATE tools SET {column} = ?1, updated_at = ?2 WHERE app_id = ?3"),
                params![value, now, item.app_id],
            )?;
        }
        Ok(())
    }

    /// 配布先フォルダに起動ファイルがあれば、**空欄だけ**埋める (Python 版 `_fill_blank_paths`)
    fn fill_blank_paths(&self, items: &[DistItem], home: &Path) -> Result<()> {
        let now = now_text();
        for item in items {
            let start = configured_start_command(item, home);
            if start.is_empty() {
                continue;
            }
            self.conn.execute(
                "UPDATE tools SET start_command = ?1, updated_at = ?2
                 WHERE app_id = ?3 AND start_command = ''",
                params![start, now, item.app_id],
            )?;
        }
        Ok(())
    }

    /// 保存の前の写し (Python 版 `tool_registry.backup`)。最新 `KEEP_BACKUPS` 個を残す
    pub fn backup(&self, placement: &Placement) -> Result<PathBuf> {
        let dir = placement.backup_dir();
        std::fs::create_dir_all(&dir)?;
        let mut target = dir.join(format!("launcher_{}.db", chrono::Local::now().format("%Y%m%d_%H%M%S")));
        let mut n = 1;
        while target.exists() {
            target = dir.join(format!("launcher_{}_{n}.db", chrono::Local::now().format("%Y%m%d_%H%M%S")));
            n += 1;
        }
        self.conn.execute("VACUUM INTO ?1", params![target.to_string_lossy()])?;
        purge_old_backups(&dir)?;
        Ok(target)
    }
}

fn columns_of(conn: &Connection, table: &str) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 無い列だけ足す (Python 版 `_add_missing_columns` と同じ考え方。Rust 版の列もここで足す)
fn add_missing_columns(conn: &Connection) -> Result<()> {
    let mut wanted: Vec<(String, String)> = Vec::new();
    let mut in_tools = false;
    for line in PYTHON_SCHEMA.lines() {
        let text = line.trim();
        if text.starts_with("CREATE TABLE IF NOT EXISTS tools") {
            in_tools = true;
            continue;
        }
        if in_tools && text.starts_with(')') {
            break;
        }
        if in_tools && !text.is_empty() && !text.contains("PRIMARY KEY") {
            let body = text.trim_end_matches(',');
            if let Some((name, def)) = body.split_once(char::is_whitespace) {
                wanted.push((name.to_string(), def.trim().to_string()));
            }
        }
    }
    for (name, def) in RUST_COLUMNS {
        wanted.push((name.to_string(), def.to_string()));
    }
    let have = columns_of(conn, "tools")?;
    for (name, mut def) in wanted {
        if !have.contains(&name) {
            if def.contains("NOT NULL") && !def.contains("DEFAULT") {
                def.push_str(" DEFAULT ''");
            }
            conn.execute(&format!("ALTER TABLE tools ADD COLUMN {name} {def}"), [])?;
        }
    }
    Ok(())
}

fn purge_old_backups(dir: &Path) -> Result<()> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("launcher_") && n.ends_with(".db"))
                .unwrap_or(false)
        })
        .collect();
    files.sort();
    files.reverse();
    for stale in files.into_iter().skip(KEEP_BACKUPS) {
        let _ = std::fs::remove_file(stale);
    }
    Ok(())
}

/// 配布先フォルダに書かれた起動ファイルを、この端末の絶対パスにする。**実在するときだけ**返す
/// (Python 版 `_configured_start_command`・`resolve_config_path`)
/// SQLite を読むだけで開いて、`to` に写しを作る (もとのファイルには書かない。試しの起動で使う)
pub fn vacuum_into(from: &Path, to: &Path) -> Result<()> {
    let c = Connection::open_with_flags(from, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    c.execute("VACUUM INTO ?1", [to.to_string_lossy()])?;
    Ok(())
}

/// この PC の設定DB の写しを取る (段階D の入れ替えの前)。ふつうに開くので、閉じたばかりのランチャーの
/// 書きかけ (WAL) も取り込んでから写す。もとの中身は変えない
pub fn backup_copy(from: &Path, to: &Path) -> Result<()> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    let c = Connection::open(from)?;
    c.busy_timeout(std::time::Duration::from_secs(10))?;
    // 同じ名前があっても失敗しないように、いったん別の名前に写してから置き換える
    let tmp = to.with_extension("db.tmp");
    let _ = std::fs::remove_file(&tmp);
    c.execute("VACUUM INTO ?1", [tmp.to_string_lossy()])?;
    drop(c);
    let _ = std::fs::remove_file(to);
    std::fs::rename(&tmp, to)?;
    Ok(())
}

pub fn configured_start_command(item: &DistItem, home: &Path) -> String {
    let resolved = resolve_config_path(item.start_command.as_deref().unwrap_or(""), home);
    if resolved.is_empty() {
        return String::new();
    }
    if Path::new(&resolved).is_file() { resolved } else { String::new() }
}

/// ホームを起点にした相対パスを許す。環境変数 (`%USERPROFILE%` など) も展開する。
/// ファイルには問い合わせず、文字の上だけで `..` を畳む
pub fn resolve_config_path(text: &str, home: &Path) -> String {
    let raw = text.trim().trim_matches('"');
    if raw.is_empty() {
        return String::new();
    }
    let expanded = crate::expand_env(raw);
    let path = PathBuf::from(&expanded);
    let joined = if path.is_absolute() || crate::looks_absolute(&expanded) {
        path
    } else {
        home.join(path)
    };
    crate::normalize_lexically(&joined).to_string_lossy().into_owned()
}
