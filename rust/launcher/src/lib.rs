//! 業務ツール統合ランチャー (Rust 版) の画面の無い部分。
//!
//! 段階C の順に部品を足す:
//! * C1 `placement` `settings` `distribution` `master` `trace` — 設定・登録・ログ
//! * C2 `process` `legacy` — いまと同じ起動・確認・停止
//! * C3 `contract` — 連携契約 v1
//! * C4 `browser` — 専用プロファイルのブラウザー画面
//!
//! Python 版 (リポジトリ直下) は切り替えが終わるまで残す。データは同じファイルを同じ形で使う。

pub mod browser;
pub mod contract;
pub mod deploy;
pub mod distribution;
pub mod fleet;
pub mod guard;
pub mod http;
pub mod legacy;
pub mod master;
pub mod master_write;
pub mod placement;
pub mod probe;
pub mod process;
pub mod runstate;
pub mod settings;
pub mod swaps;
pub mod sync;
pub mod tools;
pub mod toolswap;
pub mod trace;
pub mod webview2;

use std::fmt;
use std::path::{Component, Path, PathBuf};

/// 配る一式を作るとき (Actions) は、作るたびに違う版になるように BTL_VERSION で決める (例: 2.0.0-alpha.2.270101.0437)。
/// 同じ版の名前のまま中身だけ変わると、共有に前に置いた版がそのまま使われてしまう
pub const VERSION: &str = match option_env!("BTL_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Db(rusqlite::Error),
    Json(serde_json::Error),
    /// 決まりに合わない値 (理由は利用者に見せる文)
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Db(e) => write!(f, "設定DBを読み書きできません: {e}"),
            Error::Json(e) => write!(f, "JSON を読めません: {e}"),
            Error::Invalid(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Db(e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Json(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Python 版と同じ形の時刻 (`YYYY-mm-dd HH:MM:SS`)
pub fn now_text() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// `%NAME%` (Windows の形) と `$NAME`・`${NAME}` を環境変数で展開する。無い名前はそのまま残す
/// (Python の `os.path.expandvars` と同じ扱い)
pub fn expand_env(text: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '%' {
            if let Some(end) = chars[i + 1..].iter().position(|&x| x == '%') {
                let name: String = chars[i + 1..i + 1 + end].iter().collect();
                if !name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '(' || ch == ')') {
                    if let Ok(value) = std::env::var(&name) {
                        out.push_str(&value);
                        i += end + 2;
                        continue;
                    }
                }
            }
        } else if c == '$' {
            let (name, used) = if chars.get(i + 1) == Some(&'{') {
                match chars[i + 2..].iter().position(|&x| x == '}') {
                    Some(end) => (chars[i + 2..i + 2 + end].iter().collect::<String>(), end + 3),
                    None => (String::new(), 0),
                }
            } else {
                let name: String = chars[i + 1..].iter().take_while(|ch| ch.is_alphanumeric() || **ch == '_').collect();
                let n = name.chars().count();
                (name, n + 1)
            };
            if !name.is_empty() {
                if let Ok(value) = std::env::var(&name) {
                    out.push_str(&value);
                    i += used;
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Windows の絶対パスの形か (`C:\` `\\server\`)。Linux の試験でも Windows の道を正しく扱うため
pub fn looks_absolute(text: &str) -> bool {
    let t = text.replace('/', "\\");
    t.starts_with("\\\\") || (t.len() >= 3 && t.as_bytes()[1] == b':' && t.as_bytes()[2] == b'\\')
}

/// ファイルに問い合わせず、文字の上だけで `.` と `..` を畳む
pub fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 置き換えで書く (書きかけを読ませない)
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&temp, data)?;
    std::fs::rename(&temp, path)?;
    Ok(())
}

/// ユーザーのフォルダー
pub fn profile_dir() -> String {
    std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default()
}

/// デスクトップの道 (OneDrive に移していてもその場所)。Windows では既知フォルダーから取る
pub fn desktop_dir() -> String {
    #[cfg(windows)]
    {
        if let Some(path) = win_desktop() {
            return path;
        }
    }
    Path::new(&profile_dir()).join("Desktop").to_string_lossy().into_owned()
}

#[cfg(windows)]
fn win_desktop() -> Option<String> {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 環境変数を展開し_無い名前は残す() {
        std::env::set_var("BTL_TEST_X", "C:\\Tools");
        assert_eq!(expand_env("%BTL_TEST_X%\\日報"), "C:\\Tools\\日報");
        assert_eq!(expand_env("%BTL_NO_SUCH%\\a"), "%BTL_NO_SUCH%\\a");
        assert_eq!(expand_env("100%"), "100%");
    }

    #[test]
    fn 文字の上だけで畳む() {
        assert_eq!(normalize_lexically(Path::new("/a/b/../c/./d")), PathBuf::from("/a/c/d"));
        assert!(looks_absolute("C:\\x"));
        assert!(looks_absolute("\\\\srv\\share"));
        assert!(!looks_absolute("..\\日報\\start.bat"));
    }
}
