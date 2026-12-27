//! C4: ツールの画面を、専用プロファイルのブラウザー (アプリウィンドウ) で開く・閉じる。
//! Python 版 `launcher/browser.py` と同じ考え方:
//!
//! * Edge → Chrome → Chromium の順に探し (設定の `browser.preferred`・`extra_paths` も)、
//!   `--app=<URL> --user-data-dir=<ローカル>\browser\<app_id>` で起こす。ツールごとに別のプロファイル
//!   なので、利用者のふだんのブラウザー (Google・メールのタブ) とは別のプロセスになり、閉じても触れない
//! * 閉じるのは**ランチャーが開いた画面だけ**。開いたときの番号・起動時刻・実行ファイルの道が合うときだけ
//!   (番号の使い回しで別のプログラムを止めない)。まず窓に「閉じて」と頼み、閉じなければそのプロセスと子を止める
//! * Chromium 系が無ければ既定のブラウザーへ渡す。その画面は閉じられない (`closable = false` として知らせる)
//! * 画面を閉じる**順番**は呼び出し側が守る: 契約 v1 は「止める (--stop) → 0 なら閉じる」(連携契約 v1 §6)

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::placement::Placement;
use crate::process::{self, Identity};

pub const KNOWN: [&str; 3] = ["edge", "chrome", "chromium"];

fn windows_candidates(name: &str) -> &'static [&'static str] {
    match name {
        "edge" => &[r"%ProgramFiles%\Microsoft\Edge\Application\msedge.exe", r"%ProgramFiles(x86)%\Microsoft\Edge\Application\msedge.exe"],
        "chrome" => &[
            r"%ProgramFiles%\Google\Chrome\Application\chrome.exe",
            r"%ProgramFiles(x86)%\Google\Chrome\Application\chrome.exe",
            r"%LOCALAPPDATA%\Google\Chrome\Application\chrome.exe",
        ],
        "chromium" => &[r"%ProgramFiles%\Chromium\Application\chrome.exe", r"%LOCALAPPDATA%\Chromium\Application\chrome.exe"],
        _ => &[],
    }
}

fn posix_candidates(name: &str) -> &'static [&'static str] {
    match name {
        "edge" => &["microsoft-edge", "microsoft-edge-stable"],
        "chrome" => &["google-chrome", "google-chrome-stable"],
        "chromium" => &["chromium", "chromium-browser"],
        _ => &[],
    }
}

/// 設定 (`config/launcher.json` の `browser`)
#[derive(Debug, Clone)]
pub struct BrowserConfig {
    /// `app_window` (閉じられる) / `default` (既定のブラウザー)
    pub mode: String,
    pub preferred: Vec<String>,
    pub extra_paths: Vec<String>,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self { mode: "app_window".into(), preferred: KNOWN.iter().map(|s| s.to_string()).collect(), extra_paths: vec![] }
    }
}

impl BrowserConfig {
    pub fn load(path: &Path) -> Self {
        let mut c = Self::default();
        let Ok(text) = std::fs::read_to_string(path) else { return c };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else { return c };
        let Some(b) = v.get("browser") else { return c };
        if let Some(m) = b.get("mode").and_then(|m| m.as_str()).filter(|m| *m == "app_window" || *m == "default") {
            c.mode = m.into();
        }
        if let Some(list) = b.get("preferred").and_then(|p| p.as_array()) {
            let order: Vec<String> = list.iter().filter_map(|x| x.as_str()).filter(|x| KNOWN.contains(x)).map(str::to_string).collect();
            // 空の並びをはっきり書いたときは、extra_paths だけを使う (試験の偽ブラウザー)
            if !order.is_empty() || list.is_empty() {
                c.preferred = order;
            }
        }
        if let Some(list) = b.get("extra_paths").and_then(|p| p.as_array()) {
            c.extra_paths = list.iter().filter_map(|x| x.as_str()).filter(|x| !x.trim().is_empty()).map(|x| crate::expand_env(x)).collect();
        }
        c
    }
}

/// 使える Chromium 系のブラウザー (名前, 実行ファイル)。無ければ None
pub fn find_browser(config: &BrowserConfig) -> Option<(String, PathBuf)> {
    for name in &config.preferred {
        if cfg!(windows) {
            for c in windows_candidates(name) {
                let path = PathBuf::from(crate::expand_env(c));
                if path.is_file() {
                    return Some((name.clone(), path));
                }
            }
        } else {
            for c in posix_candidates(name) {
                if let Some(found) = which(c) {
                    return Some((name.clone(), found));
                }
            }
        }
    }
    config.extra_paths.iter().map(PathBuf::from).find(|p| p.is_file()).map(|p| ("custom".into(), p))
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?.to_string_lossy().split(if cfg!(windows) { ';' } else { ':' })
        .map(|d| Path::new(d).join(name)).find(|p| p.is_file())
}

/// ツールごとの専用プロファイル (Python 版 `profile_dir`: 英数字と - _ . 以外は _)
pub fn profile_dir(p: &Placement, app_id: &str) -> PathBuf {
    let safe: String = app_id.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    p.local_dir("browser").join(safe)
}

/// アプリウィンドウとして開く起動行の引数 (Python 版 `build_command` と同じ)
pub fn app_window_args(url: &str, profile: &Path) -> Vec<String> {
    vec![
        format!("--app={url}"),
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-session-crashed-bubble".into(),
        "--disable-background-timer-throttling".into(),
        "--disable-backgrounding-occluded-windows".into(),
        "--disable-renderer-backgrounding".into(),
    ]
}

/// ランチャーが開いた画面
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub app_id: String,
    pub url: String,
    /// 閉じられるか (専用プロファイルで開いたときだけ)
    pub closable: bool,
    pub identity: Option<Identity>,
    pub profile: PathBuf,
    /// 既定のブラウザーへ渡したときの理由
    pub note: String,
}

/// 開く。`existing` (前に開いた画面の記録) がまだ同じプロセスなら、開き直さずにそれを返す (2枚目を開かない)。
/// `executable` を渡すとそのブラウザーを使う (試験・設定のため)。`open_default` は既定のブラウザーへ渡す関数
pub fn open(
    p: &Placement,
    config: &BrowserConfig,
    app_id: &str,
    url: &str,
    existing: Option<&Identity>,
    executable: Option<&Path>,
    open_default: &dyn Fn(&str) -> bool,
) -> Session {
    open_with_prefix(p, config, app_id, url, existing, executable, &[], open_default)
}

/// `open` と同じ。`prefix` は実行ファイルのすぐ後に置く引数 (試験で、偽ブラウザーの台本の道を渡す)
#[allow(clippy::too_many_arguments)]
pub fn open_with_prefix(
    p: &Placement,
    config: &BrowserConfig,
    app_id: &str,
    url: &str,
    existing: Option<&Identity>,
    executable: Option<&Path>,
    prefix: &[String],
    open_default: &dyn Fn(&str) -> bool,
) -> Session {
    let profile = profile_dir(p, app_id);
    let base = Session { app_id: app_id.into(), url: url.into(), closable: false, identity: None, profile: profile.clone(), note: String::new() };
    if url.is_empty() {
        return Session { url: String::new(), ..base };
    }
    if let Some(id) = existing.filter(|id| id.still_same()) {
        bring_to_front(id.pid);
        return Session { closable: true, identity: Some(id.clone()), ..base };
    }
    let fallback = |note: &str| {
        let ok = open_default(url);
        Session { note: if ok { note.into() } else { format!("{note} / 既定のブラウザーへも渡せませんでした") }, ..base.clone() }
    };
    if config.mode == "default" {
        return fallback("設定で既定のブラウザーを使う指定です");
    }
    let exe = match executable.map(Path::to_path_buf).or_else(|| find_browser(config).map(|(_, e)| e)) {
        Some(e) => e,
        None => return fallback("Chromium 系のブラウザー (Edge / Chrome) が見つかりませんでした"),
    };
    if let Err(e) = std::fs::create_dir_all(&profile) {
        return fallback(&format!("プロファイルを作れませんでした: {e}"));
    }
    let mut cmd = Command::new(&exe);
    cmd.args(prefix).args(app_window_args(url, &profile)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    process::detach(&mut cmd);
    match cmd.spawn() {
        Ok(child) => {
            let id = Identity::of(child.id());
            // 子は手放す (Drop しても止まらない)。閉じるときは記録した番号・起動時刻・道で確かめる
            Session { closable: id.is_some(), identity: id, ..base }
        }
        Err(e) => fallback(&format!("ブラウザーを起こせませんでした: {e}")),
    }
}

/// 閉じる。**開いた画面と同じプロセスのときだけ**。閉じたら真 (もう無ければ真)
pub fn close(session_identity: &Identity, wait: Duration) -> bool {
    if !session_identity.still_same() {
        // もう閉じた、または番号が別のプロセスに使い回された。どちらでも、そのプロセスには触らない
        return true;
    }
    // 頼む前に、画面の子プロセスを覚えておく (番号・起動時刻・道)。親が先に終わると、子は親から辿れなくなる
    let children: Vec<Identity> = process::descendants(session_identity.pid).into_iter().filter_map(Identity::of).collect();
    // まず窓に「閉じて」と頼む (× ボタンと同じ)
    process::close_windows(session_identity.pid);
    let parent_gone = wait_until(wait, || !session_identity.still_same());
    if !parent_gone {
        // 閉じなければ、その画面のプロセスと子を止める (確かめてから)
        for d in process::descendants(session_identity.pid) {
            if let Some(i) = Identity::of(d) {
                process::terminate_verified(&i);
            }
        }
        process::terminate_verified(session_identity);
        if !wait_until(Duration::from_secs(5), || !session_identity.still_same()) {
            return false;
        }
    }
    // 親が終わったあとに残った、覚えておいた子 (同じプロセスのままのものだけ) を止める
    let left = || children.iter().filter(|c| c.still_same()).count() == 0;
    if !wait_until(Duration::from_secs(3), left) {
        for c in &children {
            process::terminate_verified(c);
        }
    }
    wait_until(Duration::from_secs(5), left)
}

fn wait_until(limit: Duration, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// その画面の窓を前に出す (動いているツールのボタンを押したとき)。Windows だけ
pub fn bring_to_front(pid: u32) -> bool {
    #[cfg(windows)]
    {
        return win_front(pid);
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

#[cfg(windows)]
fn win_front(pid: u32) -> bool {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
        ShowWindow, SW_RESTORE,
    };
    struct S {
        pid: u32,
        found: Option<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        let s = unsafe { &mut *(data.0 as *mut S) };
        let mut owner = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
        if owner == s.pid && unsafe { IsWindowVisible(hwnd) }.as_bool() && unsafe { GetWindowTextLengthW(hwnd) } > 0 {
            s.found = Some(hwnd);
            return windows::core::BOOL(0);
        }
        windows::core::BOOL(1)
    }
    let mut s = S { pid, found: None };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut s as *mut _ as isize));
        let Some(h) = s.found else { return false };
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        SetForegroundWindow(h).as_bool()
    }
}

/// 既定のブラウザーへ渡す (閉じられない)。Windows は ShellExecute、ほかは xdg-open
pub fn open_with_default_browser(url: &str) -> bool {
    if crate::http::parse_local(url).is_none() {
        return false; // この端末の URL だけ
    }
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let r = unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL) };
        return r.0 as isize > 32;
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_と同じ起動行() {
        let p = Placement::new("/h", "/l");
        let profile = profile_dir(&p, "nlm.db viewer/x");
        let expected = Path::new("/l").join("browser").join("nlm.db_viewer_x");
        assert_eq!(profile, expected);
        let a = app_window_args("http://127.0.0.1:5000/", &profile);
        assert_eq!(a[0], "--app=http://127.0.0.1:5000/");
        assert_eq!(a[1], format!("--user-data-dir={}", expected.display()));
        assert!(a.contains(&"--no-first-run".to_string()));
        assert!(a.contains(&"--disable-background-timer-throttling".to_string()));
    }

    #[test]
    fn 設定を読む() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launcher.json");
        std::fs::write(&path, r#"{"browser": {"mode": "default", "preferred": ["chrome", "foo"], "extra_paths": ["C:\\x\\b.exe", " "]}}"#).unwrap();
        let c = BrowserConfig::load(&path);
        assert_eq!(c.mode, "default");
        assert_eq!(c.preferred, vec!["chrome"]);
        assert_eq!(c.extra_paths, vec!["C:\\x\\b.exe"]);
    }
}
