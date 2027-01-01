//! 置き場所 (どこに何があるか) を決める**ただ1つの場所**。
//!
//! C0-2 で「案C: `Start.vbs` が EXE を `%LOCALAPPDATA%` の版ごとのフォルダーへ写して起動する」
//! に決めた。会社の規則 (AppLocker など) で `%LOCALAPPDATA%` からの起動が止められていたら
//! 「案B: 共有フォルダーの版ごとのフォルダーから直接起動する」に切り替える。
//! **切り替えで変わるのは、このファイルの `Layout` だけ**にする。ほかの部品は、ここで決めた
//! 道を受け取るだけで、`%LOCALAPPDATA%` や共有フォルダーの道を自分で組み立てない。
//!
//! いまの Python 版と同じ場所を使う (段階B §4):
//!
//! ```text
//! <ホーム> (共有フォルダーのランチャーのフォルダー)
//!   distribution\settings.json, password.json   配布先フォルダ
//!   config\launcher.json                       製品の既定値
//!   app\current.txt, app\<版>\                  Rust 版の EXE (案C の元・案B の起動元)
//! <ローカル> = %LOCALAPPDATA%\BusinessToolsLauncher
//!   data\launcher.db  runtime\launcher.lock  runtime\running.json  logs\  backup\  browser\
//!   app\<版>\         (案C だけ) 写した EXE
//! ```

use std::path::{Path, PathBuf};

/// Python 版と同じ: ローカルの領域を差し替える環境変数 (試験・開発用)
pub const LOCAL_DIR_ENV: &str = "BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR";
/// Python 版の `config/launcher.json` の `local_dir_name` の既定値
pub const DEFAULT_LOCAL_DIR_NAME: &str = "BusinessToolsLauncher";
/// Python 版の `LOCAL_SUBDIRS` と同じ
pub const LOCAL_SUBDIRS: [&str; 8] =
    ["runtime", "logs", "pycache", "cache", "work", "backup", "data", "browser"];

/// EXE をどこから動かすか (C0-2)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// 案C: ローカルへ写して、そこから動かす (推奨・既定)
    LocalCopy,
    /// 案B: 共有フォルダーの版ごとのフォルダーから直接動かす (`%LOCALAPPDATA%` からの起動が止められているとき)
    RunFromShare,
}

/// いまの置き方。**切り替えるときはここだけ変える**
pub const LAYOUT: Layout = Layout::LocalCopy;

#[derive(Debug, Clone)]
pub struct Placement {
    /// 共有フォルダーのランチャーのフォルダー (`Start.vbs` のあるフォルダー)
    pub home: PathBuf,
    /// `%LOCALAPPDATA%\BusinessToolsLauncher`
    pub local: PathBuf,
}

impl Placement {
    /// ホームとローカルを明示して作る (試験はかならずこれを使う)
    pub fn new(home: impl Into<PathBuf>, local: impl Into<PathBuf>) -> Self {
        Self { home: home.into(), local: local.into() }
    }

    /// ふつうの起動: ホームは `--home` で渡されたもの、ローカルは環境から決める
    pub fn from_environment(home: impl Into<PathBuf>) -> Self {
        Self::new(home, default_local_root())
    }

    // --- ホーム (共有) -------------------------------------------------
    pub fn distribution_dir(&self) -> PathBuf {
        self.home.join("distribution")
    }
    pub fn distribution_settings(&self) -> PathBuf {
        self.distribution_dir().join("settings.json")
    }
    pub fn password_file(&self) -> PathBuf {
        self.distribution_dir().join("password.json")
    }
    pub fn config_file(&self) -> PathBuf {
        self.home.join("config").join("launcher.json")
    }
    /// Rust 版の版ごとのフォルダーの親 (`<ホーム>\app`)
    pub fn shared_app_dir(&self) -> PathBuf {
        self.home.join("app")
    }
    /// いまの版の名前を書いたファイル (`<ホーム>\app\current.txt`)
    pub fn current_version_file(&self) -> PathBuf {
        self.shared_app_dir().join("current.txt")
    }

    /// 新しい版のツールを置くフォルダーの親 (`<ホーム>\app\tools`)。ツールはこれまでと同じく共有から動かす
    /// (設定を自分のフォルダーの config に持ち、全部の PC で共有するツールがあるため。ローカルには写さない)
    pub fn shared_tools_dir(&self) -> PathBuf {
        self.shared_app_dir().join("tools")
    }
    /// そのツールのその版のフォルダー
    pub fn tool_version_dir(&self, app_id: &str, version: &str) -> PathBuf {
        self.shared_tools_dir().join(app_id).join(version)
    }
    /// ツールを入れ替える前の、手元の設定や DB の写し (`<ローカル>\backup\tools`)
    pub fn tool_backup_dir(&self) -> PathBuf {
        self.backup_dir().join("tools")
    }

    // --- ローカル ---------------------------------------------------------
    pub fn local_dir(&self, name: &str) -> PathBuf {
        assert!(LOCAL_SUBDIRS.contains(&name), "未知のローカル領域: {name}");
        self.local.join(name)
    }
    pub fn settings_db(&self) -> PathBuf {
        self.local_dir("data").join("launcher.db")
    }
    pub fn backup_dir(&self) -> PathBuf {
        self.local_dir("backup")
    }
    pub fn lock_file(&self) -> PathBuf {
        self.local_dir("runtime").join("launcher.lock")
    }
    pub fn running_state(&self) -> PathBuf {
        self.local_dir("runtime").join("running.json")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.local_dir("logs")
    }
    /// ツールごとのブラウザーの専用プロファイル (Python 版と同じ `browser\<app_id>`)
    pub fn browser_profile(&self, app_id: &str) -> PathBuf {
        self.local_dir("browser").join(app_id)
    }

    // --- EXE の置き場所 (C0-2) -------------------------------------------
    /// その版の EXE を**動かす**フォルダー
    pub fn run_dir_for_version(&self, version: &str) -> PathBuf {
        match LAYOUT {
            Layout::LocalCopy => self.local.join("app").join(version),
            Layout::RunFromShare => self.shared_app_dir().join(version),
        }
    }
    /// その版の EXE の**元**のフォルダー (共有)
    pub fn source_dir_for_version(&self, version: &str) -> PathBuf {
        self.shared_app_dir().join(version)
    }
    /// 版を写しておくローカルのフォルダー (`<ローカル>\app`)。案B では写さない
    pub fn local_app_dir(&self) -> PathBuf {
        self.local.join("app")
    }
    /// 起動の前にローカルへ写すか (案C は写す。案B は共有から直接動かす)
    pub fn copies_to_local(&self) -> bool {
        LAYOUT == Layout::LocalCopy
    }
    /// 最後に使ったホームを覚えるファイル (共有につながらないときの起動に使う)
    pub fn last_home_file(&self) -> PathBuf {
        self.local.join("app").join("last_home.txt")
    }

    pub fn ensure_local_dirs(&self) -> std::io::Result<()> {
        for name in LOCAL_SUBDIRS {
            std::fs::create_dir_all(self.local.join(name))?;
        }
        Ok(())
    }
}

/// Python 版 `app_config.local_root` と同じ決め方
pub fn default_local_root() -> PathBuf {
    if let Ok(value) = std::env::var(LOCAL_DIR_ENV) {
        if !value.trim().is_empty() {
            return PathBuf::from(value.trim());
        }
    }
    if let Ok(base) = std::env::var("LOCALAPPDATA") {
        if !base.is_empty() {
            return Path::new(&base).join(DEFAULT_LOCAL_DIR_NAME);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return Path::new(&xdg).join(DEFAULT_LOCAL_DIR_NAME);
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    Path::new(&home).join(".local").join("share").join(DEFAULT_LOCAL_DIR_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_と同じ道() {
        let p = Placement::new("/share/launcher", "/local/BTL");
        assert_eq!(p.settings_db(), Path::new("/local/BTL/data/launcher.db"));
        assert_eq!(p.lock_file(), Path::new("/local/BTL/runtime/launcher.lock"));
        assert_eq!(p.running_state(), Path::new("/local/BTL/runtime/running.json"));
        assert_eq!(p.password_file(), Path::new("/share/launcher/distribution/password.json"));
        assert_eq!(p.browser_profile("nlm.db-viewer"), Path::new("/local/BTL/browser/nlm.db-viewer"));
    }

    #[test]
    fn 案cではローカルの版のフォルダーから動かす() {
        let p = Placement::new("/share/launcher", "/local/BTL");
        assert_eq!(LAYOUT, Layout::LocalCopy);
        assert_eq!(p.run_dir_for_version("2.0.0"), Path::new("/local/BTL/app/2.0.0"));
        assert_eq!(p.source_dir_for_version("2.0.0"), Path::new("/share/launcher/app/2.0.0"));
    }
}
