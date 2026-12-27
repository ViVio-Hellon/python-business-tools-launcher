//! 記録: 出来事の一覧 (CSV) とログ。Python 版 `launcher/trace.py`・`logging_utils.py` と同じ書式・同じ場所。
//!
//! * 出来事の一覧: `<出力先>\launcher\launcher_出来事_<端末名>_YYYYMM.csv`。新しく作るときだけ BOM 付き UTF-8
//!   (Excel が UTF-8 と分かるように)。列は Python 版 `EVENT_FIELDS` と同じ順
//! * 出力先: この端末の設定 (`pc_settings.log_dir`) → 配布先フォルダの `log_dir` → 既定 (`<ローカル>\logs\launcher`)。
//!   書けなければ既定へ退く。出来事の一覧が開かれていて書けないときは端末の中の同じ名前へ書く
//! * **記録で止めない**: 書けなくても呼び出し元へエラーを返さない
//! * トークンや秘密を書かない: URL の `?` 以降は書かない (連携契約 v1 §4)

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const TOOL_ID: &str = "launcher";
pub const EVENT_FIELDS: [&str; 16] = [
    "日時", "端末", "利用者", "ランチャー版", "操作ID", "種類", "結果", "ツール", "アプリID",
    "ツール版", "ポート", "PID", "経過秒", "原因", "詳細", "障害記録",
];
pub const OK: &str = "成功";
pub const FAILED: &str = "失敗";
pub const WARNING: &str = "注意";
pub const INFO: &str = "情報";
pub const CANCELLED: &str = "中止";

static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// 1行の出来事
#[derive(Debug, Clone, Default)]
pub struct Event {
    pub kind: String,
    pub result: String,
    pub op_id: String,
    pub tool_name: String,
    pub app_id: String,
    pub tool_version: String,
    pub port: i64,
    pub pid: u32,
    pub elapsed: Option<f64>,
    pub cause: String,
    pub detail: String,
    pub incident: String,
}

/// 記録を書く場所
#[derive(Debug, Clone)]
pub struct Trace {
    /// 決まった出力先 (`...\launcher`)
    pub dir: PathBuf,
    /// 退く先 (`<ローカル>\logs\launcher`)
    pub local_dir: PathBuf,
    pub launcher_version: String,
}

impl Trace {
    /// 出力先を決める。`configured` はこの端末の設定か配布先フォルダの値 (空なら既定)
    pub fn new(local_logs: &Path, configured: &str, launcher_version: &str) -> Self {
        let local_dir = local_logs.join(TOOL_ID);
        let mut dir = local_dir.clone();
        let text = configured.trim();
        if !text.is_empty() {
            let target = PathBuf::from(crate::expand_env(text)).join(TOOL_ID);
            if writable(&target) {
                dir = target;
            }
        }
        Self { dir, local_dir, launcher_version: launcher_version.into() }
    }

    pub fn events_path_in(&self, dir: &Path) -> PathBuf {
        dir.join(file_name("出来事", &[&pc_tag(), &chrono::Local::now().format("%Y%m").to_string()], ".csv"))
    }

    pub fn events_path(&self) -> PathBuf {
        self.events_path_in(&self.dir)
    }

    /// 出来事を1行残す。**失敗しても何も返さない** (記録で止めない)
    pub fn event(&self, e: &Event) {
        let row = [
            chrono::Local::now().format("%Y/%m/%d %H:%M:%S").to_string(),
            computer_name(),
            user_name(),
            self.launcher_version.clone(),
            e.op_id.clone(),
            e.kind.clone(),
            if e.result.is_empty() { INFO.into() } else { e.result.clone() },
            e.tool_name.clone(),
            e.app_id.clone(),
            e.tool_version.clone(),
            if e.port == 0 { String::new() } else { e.port.to_string() },
            if e.pid == 0 { String::new() } else { e.pid.to_string() },
            e.elapsed.map(|s| format!("{s:.1}")).unwrap_or_default(),
            redact(&e.cause),
            redact(&e.detail.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join(" / ")),
            e.incident.clone(),
        ];
        let _guard = WRITE_LOCK.lock();
        if write_row(&self.events_path(), &row).is_err() {
            let fallback = self.events_path_in(&self.local_dir);
            let _ = write_row(&fallback, &row);
        }
        self.log(
            if e.result == FAILED || e.result == WARNING { "WARNING" } else { "INFO" },
            "trace",
            &format!("[出来事] {} {} {}{}", e.kind, row[6], e.tool_name,
                     if e.cause.is_empty() { String::new() } else { format!(" — {}", redact(&e.cause)) }),
        );
    }

    /// ランチャーのログ (`<出力先>\launcher_<端末名>_YYYYMMDD.log`)。
    /// 書式は Python 版と同じ `日時 | 名前 | 段階 | 文` (日時は `YYYY/MM/DD HH:MM:SS`)
    pub fn log(&self, level: &str, name: &str, message: &str) {
        let path = self.dir.join(file_name("", &[&pc_tag(), &chrono::Local::now().format("%Y%m%d").to_string()], ".log"));
        let line = format!(
            "{} | {} | {} | {}\n",
            chrono::Local::now().format("%Y/%m/%d %H:%M:%S"),
            name,
            level,
            redact(message)
        );
        let _ = std::fs::create_dir_all(&self.dir);
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

fn write_row(path: &Path, row: &[String; 16]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let new = std::fs::metadata(path).map(|m| m.len() == 0).unwrap_or(true);
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let mut buf = Vec::new();
    if new {
        buf.extend_from_slice("\u{feff}".as_bytes());
    }
    {
        let mut writer = csv::WriterBuilder::new().terminator(csv::Terminator::CRLF).from_writer(&mut buf);
        if new {
            writer.write_record(EVENT_FIELDS).map_err(std::io::Error::other)?;
        }
        writer.write_record(row).map_err(std::io::Error::other)?;
        writer.flush()?;
    }
    file.write_all(&buf)
}

/// `launcher_[<種類>_]<…>.<拡張子>` (Python 版 `file_name`)
pub fn file_name(kind: &str, parts: &[&str], suffix: &str) -> String {
    let mut items = vec![TOOL_ID.to_string()];
    for p in std::iter::once(kind).chain(parts.iter().copied()) {
        if !p.is_empty() {
            items.push(p.to_string());
        }
    }
    items.join("_") + suffix
}

/// ファイル名に入れる端末名 (「_」は「-」に)
pub fn pc_tag() -> String {
    computer_name().replace('_', "-")
}

pub fn computer_name() -> String {
    let name = std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty()).or_else(|| std::env::var("HOSTNAME").ok()).unwrap_or_else(|| "unknown".into());
    let safe = safe(&name);
    if safe.is_empty() { "unknown".into() } else { safe }
}

pub fn user_name() -> String {
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default()
}

/// ファイル名に使える形へ (Python 版 `_safe`)
pub fn safe(text: &str) -> String {
    let mut out = String::new();
    let mut last_sep = false;
    for c in text.chars() {
        let bad = matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_whitespace();
        if bad {
            if !last_sep {
                out.push('_');
            }
            last_sep = true;
        } else {
            out.push(c);
            last_sep = false;
        }
    }
    out.trim_matches('_').to_string()
}

/// URL の `?` 以降 (トークンが入りうる) を伏せる (連携契約 v1 §4)
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, word) in text.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if (word.starts_with("http://") || word.starts_with("https://")) && word.contains('?') {
            out.push_str(&word[..word.find('?').unwrap()]);
            out.push_str("?…");
        } else {
            out.push_str(word);
        }
    }
    out
}

fn writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".write_test_{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ファイル名は_python_と同じ決まり() {
        assert_eq!(file_name("出来事", &["PC-1", "202612"], ".csv"), "launcher_出来事_PC-1_202612.csv");
        assert_eq!(file_name("", &["PC-1", "20261227"], ".log"), "launcher_PC-1_20261227.log");
        assert_eq!(safe("NLM NGY:24/06"), "NLM_NGY_24_06");
    }

    #[test]
    fn url_の問い合わせ部分を伏せる() {
        assert_eq!(redact("開いた http://127.0.0.1:5432/?token=abc です"), "開いた http://127.0.0.1:5432/?… です");
        assert_eq!(redact("http://127.0.0.1:1/"), "http://127.0.0.1:1/");
    }

    #[test]
    fn 新しい一覧だけ_bom_と見出しを書く() {
        let dir = tempfile::tempdir().unwrap();
        let t = Trace::new(dir.path(), "", "2.0.0");
        t.event(&Event { kind: "起動".into(), result: OK.into(), tool_name: "日報".into(), ..Default::default() });
        t.event(&Event { kind: "停止".into(), ..Default::default() });
        let bytes = std::fs::read(t.events_path()).unwrap();
        assert!(bytes.starts_with("\u{feff}".as_bytes()));
        let text = String::from_utf8(bytes).unwrap();
        assert_eq!(text.matches("日時,端末").count(), 1);
        assert_eq!(text.matches('\u{feff}').count(), 1);
        assert!(text.contains(",起動,成功,日報,"));
        assert!(text.contains(",停止,情報,"));
    }
}
