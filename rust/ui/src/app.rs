//! ランチャーの本体 (画面と本体のつなぎ)。並びと働きは Python 版 (launcher/ui/bar.py・app_manager.py) と同じ。
//! 項目の対応は docs/段階C5_項目一覧.md。
//!
//! * 時間のかかる仕事 (起動・停止・確認・マスタ) は別のスレッドで行い、結果を画面のスレッドへ戻す
//! * 置き場所はすべて `launcher::placement` から受け取る (案B に切り替えるときは placement だけ)

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use launcher::browser::{self, BrowserConfig};
use launcher::distribution::{self, PasswordState};
use launcher::placement::Placement;
use launcher::process::Identity;
use launcher::settings::{Contract, Settings, Tool};
use launcher::sync::{self, SyncResult};
use launcher::trace::{self, Event, Trace};
use launcher::{deploy, fleet, guard, legacy, runstate, tools};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak};

use crate::settings_ctl;
use crate::{native, screen, BarTool, BarWindow, MessageWindow, PasswordWindow, ProgressWindow, Step};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// 知らせ・確かめを出さない (bat に --quiet を付けたとき。自動の試験だけで使う)
pub static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub const NAME: &str = "業務ツール統合ランチャー";
pub const START_TIMEOUT: Duration = Duration::from_secs(90);
pub const DEFAULT_SELECT_OVER: i32 = 6;
pub const BOTTOM_MARGIN: i32 = 48;
pub const EDGE_MARGIN: i32 = 16;

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub home: Option<PathBuf>,
    pub local: Option<PathBuf>,
    pub offline: bool,
    pub trial: bool,
    pub trial_dir: Option<PathBuf>,
    pub trial_reset: bool,
    pub exe_dir: PathBuf,
}

/// ツールの状態 (バーのボタンの色と状態の文)
#[derive(Debug, Clone, PartialEq)]
pub enum ToolState {
    Idle,
    Starting(Instant),
    Running,
    Stopping,
    Error(String),
}

pub struct App {
    pub p: Placement,
    pub trial: bool,
    pub offline: bool,
    pub trace: Trace,
    pub tools: Vec<Tool>,
    pub states: BTreeMap<String, ToolState>,
    pub sessions: BTreeMap<String, browser::Session>,
    pub blocked: BTreeMap<String, String>,
    pub launcher_mark: bool,
    pub selected: String,
    pub engaged: bool,
    pub detail: String,
    pub incident: String,
    pub last_sync: SyncResult,
    pub newer: Option<String>,
    pub settings_open: bool,
    pub closing: bool,
    pub bar: Weak<BarWindow>,
    pub progress: Option<ProgressWindow>,
    pub progress_for: String,
    pub progress_hidden: bool,
    pub password_ok: bool,
    pub refused: BTreeSet<String>,
    pub last_place: Option<(i32, i32)>,
    pub manual_place: Option<(i32, i32)>,
    /// 起動中のツールの進み具合 (progress の message と、いまの待つ上限)
    pub waiting: BTreeMap<String, (String, Duration)>,
}

pub type Shared = Rc<RefCell<App>>;

impl App {
    pub fn settings(&self) -> Option<Settings> {
        Settings::open(&self.p.settings_db()).ok()
    }
    pub fn tool(&self, app_id: &str) -> Option<Tool> {
        self.tools.iter().find(|t| t.app_id == app_id).cloned()
    }
    pub fn name_of(&self, app_id: &str) -> String {
        self.tool(app_id).map(|t| if t.display_name.is_empty() { t.app_id } else { t.display_name }).unwrap_or(app_id.to_string())
    }
    pub fn pc_setting(&self, key: &str) -> String {
        self.settings().and_then(|s| s.get_pc_setting(key).ok()).unwrap_or_default()
    }
    pub fn master_path(&self) -> Option<PathBuf> {
        let text = self.master_text();
        if text.trim().is_empty() { None } else { Some(launcher::master::path_for(&text, &self.p.home)) }
    }
    pub fn master_text(&self) -> String {
        let own = self.pc_setting(sync::MASTER_KEY);
        if !own.trim().is_empty() || self.trial {
            return own;
        }
        distribution::load_settings(&self.p.distribution_settings()).map(|d| d.tool_master).unwrap_or_default()
    }
    pub fn running_ids(&self) -> Vec<String> {
        self.states.iter().filter(|(_, s)| matches!(s, ToolState::Running)).map(|(a, _)| a.clone()).collect()
    }
    pub fn busy_ids(&self) -> Vec<String> {
        self.states.iter().filter(|(_, s)| matches!(s, ToolState::Starting(_) | ToolState::Stopping)).map(|(a, _)| a.clone()).collect()
    }
}

// ------------------------------------------------------------------ 起動
pub fn fatal(message: &str) {
    if let Ok(w) = MessageWindow::new() {
        w.set_heading(NAME.into());
        w.set_message(message.into());
        w.set_buttons(ModelRc::new(VecModel::from(vec![SharedString::from("閉じる")])));
        w.on_answered(|_| { let _ = slint::quit_event_loop(); });
        let _ = w.run();
    } else {
        eprintln!("{message}");
    }
}

/// 確かめの窓 (Windows の標準の窓。画面のイベントループを始める前に使う)。
/// buttons が2つなら「いいえ」「はい」として、はい = 1 / いいえ = 0 を返す。1つなら OK = 0
pub fn ask_blocking(text: &str, buttons: &[&str]) -> i32 {
    // --quiet (自動の試験): 聞かずに「はい」として進める。ふだんはいつも聞く
    if QUIET.load(std::sync::atomic::Ordering::Relaxed) {
        return if buttons.len() >= 2 { 1 } else { 0 };
    }
    native::message_box(NAME, text, buttons.len() >= 2)
}

/// いまのランチャー (Python 版) のフォルダーか (Start.vbs と launcher.py がある)
fn is_launcher_home(dir: &Path) -> bool {
    // 空や相対の道は使わない (いまいるフォルダーを、いまのランチャーと取り違えない)
    (dir.is_absolute() || launcher::looks_absolute(&dir.to_string_lossy()))
        && dir.join("Start.vbs").is_file() && dir.join("launcher.py").is_file()
}

/// いまのランチャーの場所を、この PC の手がかりから見つける (書き換えの手間をなくす)。
/// 1. 動いているいまのランチャーのロック (app_root) / 2. いまのランチャーの記録 (「アプリ本体: …」の行。新しい順) /
/// 3. デスクトップ・スタートメニューの Start.vbs へのショートカット。見つからなければ None
pub fn find_python_home(real_local: &Path) -> Option<PathBuf> {
    if let Some(info) = guard::read(&real_local.join("runtime").join("launcher.lock")) {
        let d = PathBuf::from(&info.app_root);
        if is_launcher_home(&d) { return Some(d); }
    }
    // 記録: ローカルの logs\launcher と、設定DB の log_dir (読むだけ)
    let mut dirs = vec![real_local.join("logs").join("launcher"), real_local.join("logs")];
    if let Ok(s) = Settings::open_read_only(&real_local.join("data").join("launcher.db")) {
        let d = s.get_pc_setting("log_dir").unwrap_or_default();
        if !d.trim().is_empty() { dirs.push(PathBuf::from(launcher::expand_env(d.trim())).join("launcher")); }
    }
    let mut logs: Vec<(std::time::SystemTime, PathBuf)> = dirs.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .map(|e| e.path()).filter(|p| p.extension().map(|x| x == "log").unwrap_or(false))
        .filter_map(|p| p.metadata().and_then(|m| m.modified()).ok().map(|t| (t, p))).collect();
    logs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, log) in logs.iter().take(30) {
        let bytes = std::fs::read(log).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines().rev() {
            if let Some(i) = line.find("アプリ本体: ") {
                let d = PathBuf::from(line[i + "アプリ本体: ".len()..].trim());
                if is_launcher_home(&d) { return Some(d); }
            }
        }
    }
    for lnk in shortcut_candidates() {
        if let Some(target) = native::shortcut_target(&lnk) {
            if target.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("Start.vbs")).unwrap_or(false) {
                if let Some(d) = target.parent() { if is_launcher_home(d) { return Some(d.to_path_buf()); } }
            }
        }
    }
    None
}

fn shortcut_candidates() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(launcher::desktop_dir())];
    for v in ["APPDATA", "PUBLIC", "ProgramData"] {
        if let Ok(base) = std::env::var(v) {
            let b = PathBuf::from(base);
            dirs.push(b.join("Microsoft").join("Windows").join("Start Menu").join("Programs"));
            dirs.push(b.join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("Startup"));
            dirs.push(b.join("Desktop"));
        }
    }
    dirs.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten()).map(|e| e.path())
        .filter(|p| p.extension().map(|x| x.eq_ignore_ascii_case("lnk")).unwrap_or(false)).collect()
}

/// ロックを持っているランチャー (新旧どちらでも) が動いていれば、閉じてよいかを聞いて閉じる。
/// 番号・起動時刻・道を確かめてから止める (名前では止めない)。ツールは止めない
pub fn close_running_launcher(lock: &Path, question: &str) -> Result<(), String> {
    let Some(info) = guard::real_launcher_running(&lock.to_path_buf()) else { return Ok(()) };
    if ask_blocking(question, &["いいえ", "はい"]) != 1 {
        return Err("やめました (いまのランチャーはそのままです)。".into());
    }
    close_launcher_now(&info)
}

/// 閉じてよいと聞いたあとで、動いているランチャーを閉じる (ロックの記録と、起動時刻で同じものと確かめてから)
pub fn close_launcher_now(info: &guard::LockInfo) -> Result<(), String> {
    let id = Identity::of(info.pid).filter(|_| guard::holder_alive(info)).ok_or("いまのランチャーを確かめられませんでした")?;
    launcher::process::close_windows(id.pid);
    let end = Instant::now() + Duration::from_secs(5);
    while id.still_same() && Instant::now() < end { std::thread::sleep(Duration::from_millis(200)); }
    if id.still_same() { launcher::process::terminate_verified(&id); }
    let end = Instant::now() + Duration::from_secs(5);
    while id.still_same() && Instant::now() < end { std::thread::sleep(Duration::from_millis(200)); }
    if id.still_same() { return Err("いまのランチャーを閉じられませんでした。手で［終了］してから、もう一度ためしてください。".into()); }
    Ok(())
}

/// 試験のときだけ: 途中で失敗させる (守りの試験。BTL_TEST_FAIL=<場所>)。ふだんは何もしない
pub fn test_fail(point: &str) -> Result<(), String> {
    if std::env::var("BTL_TEST_FAIL").map(|v| v == point).unwrap_or(false) {
        return Err(format!("(試験) {point} で止めました"));
    }
    Ok(())
}

/// 段階D: この PC だけ新しいランチャーに入れ替える / 戻す。どちらも bat のダブルクリックだけで済むようにする。
/// * 入れ替え: 先に全部を確かめる (pilot.txt・版のフォルダー・共有につながるか) → いまのランチャーを閉じる (聞いてから) →
///   設定DB の写し (取れなければ入れ替えない) → この PC だけの版 (current_local.txt) → ショートカットを app\Start.vbs へ →
///   戻すための bat を この PC の中にも置く → 新しいランチャーを起動。途中で失敗したら、変えたものを元に戻す
/// * 戻し: 新しいランチャーを閉じる → ショートカットを元に戻す → current_local.txt を消す → いまの (Python 版) ランチャーを起動。
///   共有につながらないときも、戻す設定 (ショートカット・current_local.txt) だけは行う
/// 共有の Start.vbs・current.txt・マスタは変えない (ほかの PC はいまのまま)
pub fn switch_this_pc(opts: &Options, back: bool) -> Result<String, String> {
    let raw_home = opts.home.clone().map(|h| launcher::normalize_lexically(&h)).ok_or("ランチャーのフォルダーが分かりません (bat から起動してください)")?;
    let reachable = raw_home.join("Start.vbs").is_file();
    let local = opts.local.clone().unwrap_or_else(launcher::placement::default_local_root);
    let p = Placement::new(raw_home.clone(), local.clone());
    let lock = p.lock_file();
    let record = p.local_app_dir().join("switch_shortcuts.json");
    let new_vbs = raw_home.join("app").join("Start.vbs");
    let old_vbs = raw_home.join("Start.vbs");
    if back {
        return switch_back(&p, &lock, &record, &old_vbs, reachable);
    }
    // --- 先に全部を確かめる (ここで止まるときは、何も変えていない) ---
    if !reachable {
        return Err(format!("共有のランチャーのフォルダーにつながりません。\n{}\n何も変えていません。共有につながってから、もう一度ためしてください。", raw_home.display()));
    }
    let version = std::fs::read_to_string(raw_home.join("app").join("pilot.txt")).ok().map(|s| s.trim_start_matches('\u{feff}').trim().to_string())
        .filter(|v| !v.is_empty()).ok_or("app\\pilot.txt がありません。先に「共有に置く.bat」を実行してください。\n何も変えていません。")?;
    if !deploy::valid_version_name(&version) {
        return Err(format!("app\\pilot.txt の版の名前が正しくありません ({version})。\n何も変えていません。"));
    }
    let ver_dir = raw_home.join("app").join(&version);
    if deploy::sizes_match(&ver_dir).is_err() {
        return Err(format!("版のフォルダーがありません (またはそろっていません): {}\n先に「共有に置く.bat」を実行してください。\n何も変えていません。", ver_dir.display()));
    }
    if !new_vbs.is_file() {
        return Err(format!("{} がありません。先に「共有に置く.bat」を実行してください。\n何も変えていません。", new_vbs.display()));
    }
    // 設定DB の写しが取れるか (取れなければ入れ替えない)。いまのランチャーを閉じる前に、まず写しを試す
    let _ = p.ensure_local_dirs();
    let db = p.settings_db();
    let backup_to = p.backup_dir().join(format!("launcher_入れ替え前_{}.db", launcher::now_text().replace(['-', ':', ' ', '/'], "")));
    if db.is_file() {
        launcher::settings::backup_copy(&db, &backup_to).and_then(|_| { test_fail("backup").map_err(launcher::Error::Invalid) })
            .map_err(|e| { let _ = std::fs::remove_file(&backup_to); format!("設定DB の写しを取れませんでした ({e})。\n入れ替えをやめました。何も変えていません。") })?;
    }
    let python_was_running = guard::real_launcher_running(&lock).is_some();
    close_running_launcher(&lock, "いまのランチャーが動いています。\nこの PC を新しいランチャーに入れ替えるため、閉じてよいですか?\n(ツールは止めません)")?;
    // 閉じている間に変わったかもしれないので、もう一度写す (いまのランチャーが閉じてから)
    if db.is_file() {
        let _ = launcher::settings::backup_copy(&db, &backup_to);
    }
    // --- ここから変える。失敗したら、変えたものを元に戻す ---
    let mut changed: Vec<(String, String)> = Vec::new();
    // もう一度行ったとき (新しい版のランチャーへ上げるときなど) も、はじめの入れ替えの記録を残す (戻せるように)
    let first: Vec<(String, String)> = std::fs::read_to_string(&record).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let was_local = std::fs::read_to_string(p.local_app_dir().join("current_local.txt")).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let result = (|| -> Result<(), String> {
        deploy::set_local_current(&p, Some(&version))?;
        for lnk in shortcut_candidates() {
            if let Some(t) = native::shortcut_target(&lnk) {
                if fleet::normalize(&t.to_string_lossy()) == fleet::normalize(&old_vbs.to_string_lossy()) {
                    if !native::set_shortcut_target(&lnk, &new_vbs) { return Err(format!("ショートカットを書き換えられませんでした: {}", lnk.display())); }
                    changed.push((lnk.display().to_string(), t.display().to_string()));
                }
            }
        }
        let desk = PathBuf::from(launcher::desktop_dir()).join(format!("{NAME}.lnk"));
        if !changed.iter().any(|(l, _)| PathBuf::from(l) == desk) && !desk.exists() {
            if native::set_shortcut_target(&desk, &new_vbs) { changed.push((desk.display().to_string(), String::new())); }
        }
        test_fail("shortcuts")?;
        // 共有につながらないときも戻せるように、戻すための exe と bat を この PC の中に置く
        let keep = p.local_app_dir().join("戻す");
        std::fs::create_dir_all(&keep).map_err(|e| e.to_string())?;
        std::fs::copy(ver_dir.join(deploy::EXE), keep.join(deploy::EXE)).map_err(|e| format!("戻すための exe を置けませんでした: {e}"))?;
        let bat = format!("@echo off\r\nrem この PC を、いまのランチャー (Python 版) に戻します (共有につながらないときも、戻す設定だけはできます)\r\nstart \"\" /wait \"%~dp0{}\" --switch-back --home \"{}\" %*\r\nexit /b %errorlevel%\r\n", deploy::EXE, raw_home.display());
        let (enc, _, _) = encoding_cp932(&bat);
        std::fs::write(keep.join("この PC を元のランチャーに戻す.bat"), enc).map_err(|e| e.to_string())?;
        let mut all = first.clone();
        all.extend(changed.iter().filter(|(l, _)| !first.iter().any(|(f, _)| f == l)).cloned());
        std::fs::write(&record, serde_json::to_string_pretty(&all).unwrap()).map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = result {
        // 元に戻す
        for (lnk, target) in &changed {
            let l = PathBuf::from(lnk);
            if target.is_empty() { let _ = std::fs::remove_file(&l); } else { native::set_shortcut_target(&l, Path::new(target)); }
        }
        let _ = deploy::set_local_current(&p, was_local.as_deref());
        if first.is_empty() { let _ = std::fs::remove_file(&record); } else { let _ = std::fs::write(&record, serde_json::to_string_pretty(&first).unwrap()); }
        let mut note = String::new();
        if python_was_running {
            start_vbs(if was_local.is_some() { &new_vbs } else { &old_vbs });
            if !wait_for_launcher(&lock, 60) { note = "\nいまのランチャーの起動を確かめられませんでした。手で起動してください。".into(); }
        }
        return Err(format!("入れ替えの途中で止まりました ({e})。\n変えたもの (ショートカット・この PC だけの版) は元に戻しました。{note}"));
    }
    start_vbs(&new_vbs);
    let started = wait_for_launcher(&lock, 60);
    Ok(format!("{}この PC を新しいランチャー ({version}) に入れ替えました。\n設定DB の写し: {}\nショートカット: {} 件を向け直しました。\n戻すときは「この PC を元のランチャーに戻す.bat」をダブルクリックしてください。\n(共有につながらないときは、{} にある同じ名前の bat で戻せます)",
        if started { "" } else { "(新しいランチャーの起動を確かめられませんでした。共有の app\\Start.vbs から起動してください)\n" },
        if db.is_file() { backup_to.display().to_string() } else { "(設定DB はまだありません)".into() }, changed.len(), p.local_app_dir().join("戻す").display()))
}

fn switch_back(p: &Placement, lock: &Path, record: &Path, old_vbs: &Path, reachable: bool) -> Result<String, String> {
    close_running_launcher(lock, "新しいランチャーが動いています。\n元のランチャーに戻すため、閉じてよいですか?\n(ツールは止めません)")?;
    // ツールを入れ替えてあれば、元の行 (前の版・前の方式) に直してから渡す。入れ替えの記録は残す (また新しいランチャーにすると続きから使える)
    if p.settings_db().is_file() {
        Settings::open(&p.settings_db()).and_then(|s| launcher::swaps::restore_bases(&s))
            .map_err(|e| format!("ツールの設定を前の版に戻せませんでした ({e})。\nランチャーは戻していません。もう一度ためしてください。"))?;
    }
    let changed: Vec<(String, String)> = std::fs::read_to_string(record).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut restored = 0;
    for (lnk, target) in &changed {
        let l = PathBuf::from(lnk);
        if target.is_empty() { if std::fs::remove_file(&l).is_ok() { restored += 1; } }
        else if native::set_shortcut_target(&l, Path::new(target)) { restored += 1; }
    }
    let _ = std::fs::remove_file(record);
    deploy::set_local_current(p, None)?;
    if reachable {
        start_vbs(old_vbs);
        let started = wait_for_launcher(lock, 60);
        Ok(format!("この PC を元のランチャーに戻しました。\nショートカット: {restored} 件を元に戻しました。{}", if started { "" } else { "\n元のランチャーの起動を確かめられませんでした。いつもどおり手で起動してください。" }))
    } else {
        Ok(format!("共有のランチャーのフォルダーにつながらないため、元のランチャーは起動していません。\n戻す設定 (ショートカット {restored} 件・この PC だけの版) は済ませました。共有につながったら、いつもどおり起動してください。"))
    }
}

/// bat に書く文字 (日本語の Windows の cmd は CP932 で読む)
fn encoding_cp932(text: &str) -> (Vec<u8>, (), ()) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Globalization::{WideCharToMultiByte, CP_ACP};
        let w: Vec<u16> = text.encode_utf16().collect();
        let n = WideCharToMultiByte(CP_ACP, 0, &w, None, None, None);
        if n > 0 {
            let mut out = vec![0u8; n as usize];
            WideCharToMultiByte(CP_ACP, 0, &w, Some(&mut out), None, None);
            return (out, (), ());
        }
    }
    (text.as_bytes().to_vec(), (), ())
}

/// 共有の app\ の直下に置くファイル
pub const SHARE_FILES: [&str; 7] = ["Start.vbs", "この PC を新しいランチャーにする.bat", "この PC を元のランチャーに戻す.bat",
    "ツールを入れ替える.bat", "ツールを元に戻す.bat", "ツールを全部のPCに広げる.bat", "ツールを全部のPCで元に戻す.bat"];

/// 段階D の「0. 共有フォルダーに置く」: zip を展開した所 (`from`) から、共有のランチャーのフォルダーの app\ へ置く。
/// 置き場所は自動で見つけ (見つからないときだけ選ぶ窓)、「ここに置いてよいですか?」と聞いてから置く。
/// 足すのは app\ の中だけ (版のフォルダー・manifest.txt・pilot.txt・Start.vbs・bat)。いまの Start.vbs・マスタ・設定DB は変えない。
/// app\current.txt は作らない。途中で失敗したら、この回に足したものを片付ける。もう一度実行しても壊れない
pub fn place_on_share(opts: &Options, from: &Path) -> Result<String, String> {
    let need: Vec<&str> = [deploy::EXE, "launcher-waiter.exe"].iter().chain(SHARE_FILES.iter()).cloned().collect();
    let missing: Vec<&str> = need.iter().filter(|n| !from.join(n).is_file()).cloned().collect();
    if !missing.is_empty() {
        return Err(format!("zip の中のファイルが足りません: {}\nzip をもう一度、全部展開してください。", missing.join("、")));
    }
    let local = opts.local.clone().unwrap_or_else(launcher::placement::default_local_root);
    let mut home = opts.home.clone().map(|h| launcher::normalize_lexically(&h)).filter(|h| is_launcher_home(h)).or_else(|| find_python_home(&local));
    if home.is_none() {
        ask_blocking("いまのランチャーの場所が見つかりませんでした。\n次の窓で、いまのランチャーのフォルダー (Start.vbs のある共有フォルダー) を選んでください。", &["フォルダーを選ぶ"]);
        home = native::pick_folder(None, "いまのランチャーのフォルダー (Start.vbs のある所) を選ぶ").filter(|h| is_launcher_home(h));
    }
    let home = home.ok_or("いまのランチャーのフォルダー (Start.vbs と launcher.py のある所) が選ばれなかったので、何も置いていません。")?;
    if ask_blocking(&format!("次の場所に、新しいランチャーを置きます。\n\n{}\\app\\\n\n足すのは app の中だけです (いまの Start.vbs・マスタ・設定DB は変えません)。\nここに置いてよいですか?", home.display()), &["いいえ", "はい"]) != 1 {
        return Err("置くのをやめました。何も置いていません。".into());
    }
    let app = home.join("app");
    let version = VERSION.to_string();
    let mut added: Vec<PathBuf> = Vec::new();
    let r = (|| -> Result<(), String> {
        if !app.exists() {
            std::fs::create_dir_all(&app).map_err(|e| format!("{} を作れません: {e}", app.display()))?;
            added.push(app.clone());
        }
        let target = app.join(&version);
        if deploy::sizes_match(&target).is_err() {
            if target.exists() {
                // そろっていない版 (前の失敗の残り): 置き直す
                std::fs::remove_dir_all(&target).map_err(|e| format!("そろっていない {} を片付けられません: {e}", target.display()))?;
            }
            let stage = std::env::temp_dir().join(format!("btl_place_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&stage);
            std::fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
            for n in [deploy::EXE, "launcher-waiter.exe"] {
                std::fs::copy(from.join(n), stage.join(n)).map_err(|e| format!("{n} を写せません: {e}"))?;
            }
            let res = deploy::publish(&home, &version, &stage);
            let _ = std::fs::remove_dir_all(&stage);
            res?;
            added.push(target.clone());
        }
        test_fail("place")?;
        for n in SHARE_FILES {
            let to = app.join(n);
            let fresh = !to.exists();
            std::fs::copy(from.join(n), &to).map_err(|e| format!("{n} を置けません: {e}"))?;
            if fresh { added.push(to); }
        }
        let pilot = app.join("pilot.txt");
        let fresh = !pilot.exists();
        launcher::write_atomic(&pilot, version.as_bytes()).map_err(|e| e.to_string())?;
        if fresh { added.push(pilot); }
        Ok(())
    })();
    if let Err(e) = r {
        for a in added.iter().rev() {
            if a.is_dir() { let _ = std::fs::remove_dir_all(a); } else { let _ = std::fs::remove_file(a); }
        }
        return Err(format!("置く途中で止まりました ({e})。\nこの回に置きかけたものは片付けました。もう一度実行できます。"));
    }
    Ok(format!("新しいランチャー ({version}) を置きました。\n{}\\\n\nほかの PC は、いまのランチャーのままです。\n1台だけ入れ替えるときは、その PC で app の中の「この PC を新しいランチャーにする.bat」をダブルクリックしてください。", app.display()))
}

/// 起動したランチャー (新旧どちらでも) がロックを取るまで待つ (最大 `secs` 秒)。
/// 起動を頼んですぐ戻ると、その間に次の操作 (もう一度の入れ替えなど) が始まり、2つのランチャーが同時に動くことがあった
pub fn wait_for_launcher(lock: &Path, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if guard::real_launcher_running(&lock.to_path_buf()).is_some() { return true; }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}

pub fn start_vbs(vbs: &Path) {
    let mut cmd = std::process::Command::new("wscript.exe");
    cmd.arg(vbs);
    if let Some(d) = vbs.parent() { cmd.current_dir(d); }
    launcher::process::detach(&mut cmd);
    let _ = cmd.spawn();
}

/// 試しの起動: 本物を読むだけで写し、写しの場所と、いまのランチャーの場所を返す
fn prepare_trial(opts: &Options) -> Result<(Placement, Option<PathBuf>), String> {
    let real_local = opts.local.clone().unwrap_or_else(launcher::placement::default_local_root);
    let trial_root = opts.trial_dir.clone().unwrap_or_else(|| {
        real_local.parent().map(|d| d.join("BusinessToolsLauncher-trial")).unwrap_or_else(|| PathBuf::from("BusinessToolsLauncher-trial"))
    });
    let mut real_home = opts.home.clone().filter(|h| h.is_dir()).or_else(|| find_python_home(&real_local));
    if real_home.is_none() {
        // 見つからないときだけ、フォルダーを選ぶ窓を出す
        ask_blocking("いまのランチャーの場所が見つかりませんでした。\n次の窓で、いまのランチャーのフォルダー (Start.vbs のある共有フォルダー) を選んでください。", &["フォルダーを選ぶ"]);
        real_home = native::pick_folder(None, "いまのランチャーのフォルダー (Start.vbs のある所) を選ぶ");
        if real_home.is_none() { return Err("いまのランチャーの場所が選ばれなかったので、試しをやめました。".into()); }
    }
    // いまのランチャーが動いていれば、閉じてよいかを聞く (同じ PC で同時に動かさない)
    close_running_launcher(&real_local.join("runtime").join("launcher.lock"),
        "いまのランチャーが動いています。\n試しを始めるため、いまのランチャーを閉じてよいですか?\n(ツールは止めません。試しが終わったら、いまのランチャーを起動し直します)")?;
    let local = trial_root.join("local");
    let home = trial_root.join("home");
    let share = trial_root.join("share");
    let db = local.join("data").join("launcher.db");
    if opts.trial_reset && trial_root.exists() {
        let _ = std::fs::remove_dir_all(&trial_root);
    }
    if !db.exists() {
        std::fs::create_dir_all(local.join("data")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&share).map_err(|e| e.to_string())?;
        let real_db = real_local.join("data").join("launcher.db");
        if real_db.exists() {
            copy_sqlite(&real_db, &db)?;
        }
        // 配布先フォルダ (settings.json・password.json) を写す
        if let Some(h) = &real_home {
            let src = h.join("distribution");
            for name in ["settings.json", "password.json"] {
                if src.join(name).is_file() {
                    std::fs::create_dir_all(home.join("distribution")).map_err(|e| e.to_string())?;
                    std::fs::copy(src.join(name), home.join("distribution").join(name)).map_err(|e| e.to_string())?;
                }
            }
        }
        let s = Settings::open(&db).map_err(|e| e.to_string())?;
        // マスタを写し、写しを使うようにする
        let master_text = {
            let own = s.get_pc_setting(sync::MASTER_KEY).unwrap_or_default();
            if own.trim().is_empty() {
                real_home.as_ref().and_then(|h| distribution::load_settings(&h.join("distribution").join("settings.json")).ok()).map(|d| d.tool_master).unwrap_or_default()
            } else {
                own
            }
        };
        if !master_text.trim().is_empty() {
            let base = real_home.clone().unwrap_or_default();
            let real_master = launcher::master::path_for(&master_text, &base);
            let copy = share.join(launcher::master::FILE_NAME);
            if real_master.is_file() {
                copy_sqlite(&real_master, &copy)?;
                let _ = s.set_pc_setting(sync::MASTER_KEY, &copy.to_string_lossy());
            } else {
                let _ = s.set_pc_setting(sync::MASTER_KEY, "");
            }
        }
        // 記録は写しの中だけに書く (共有のログの場所を使わない)
        let _ = s.set_pc_setting("log_dir", "");
        std::fs::write(trial_root.join("README_試し.txt"), format!(
            "業務ツール統合ランチャー Rust 版の試しのフォルダーです。\r\n\
             本物の設定DB・ツール管理マスタは読んだだけで、書いていません。\r\n\
             写した元:\r\n  設定DB: {}\r\n  ホーム: {}\r\n\
             消してかまいません (次に --trial で起動すると、また写します)。\r\n",
            real_db.display(), real_home.as_ref().map(|h| h.display().to_string()).unwrap_or("(なし)".into())))
            .map_err(|e| e.to_string())?;
    }
    Ok((Placement::new(home, local), real_home))
}

/// SQLite を読むだけで開き、写しを作る (VACUUM INTO。もとのファイルには書かない)
fn copy_sqlite(from: &Path, to: &Path) -> Result<(), String> {
    use rusqlite_shim::copy;
    copy(from, to).map_err(|e| format!("{} を写せません: {e}", from.display()))
}

mod rusqlite_shim {
    pub fn copy(from: &std::path::Path, to: &std::path::Path) -> Result<(), String> {
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let _ = std::fs::remove_file(to);
        launcher::settings::vacuum_into(from, to).map_err(|e| e.to_string())
    }
}

pub fn run(opts: Options) -> Result<(), String> {
    let mut python_home = None;
    let p = if opts.trial {
        let (p, h) = prepare_trial(&opts)?;
        python_home = h;
        p
    } else {
        let home = opts.home.clone().ok_or("--home <ランチャーのフォルダー> を指定してください (ふつうは Start.vbs が指定します)")?;
        match &opts.local {
            Some(l) => Placement::new(home, l.clone()),
            None => Placement::from_environment(home),
        }
    };
    let _ = p.ensure_local_dirs();
    // 自分のフォルダーの中身を確かめる (C6。ローカルの写しが壊れていれば消して、Start.vbs で写し直す)
    if !opts.trial && opts.exe_dir.join(deploy::MANIFEST).is_file() {
        if let Err(why) = deploy::self_check(&p, &opts.exe_dir) {
            return Err(format!("ランチャーのファイルが壊れています。\n{why}\nもう一度 Start.vbs から起動してください。"));
        }
    }
    // 試しのときは、本物のロックも持つ (試している間に、いまのランチャーが起動しないように。
    // ロックのファイルだけで、設定DB・マスタには書かない)
    let real_lock = if opts.trial {
        let real_local = opts.local.clone().unwrap_or_else(launcher::placement::default_local_root);
        let path = real_local.join("runtime").join("launcher.lock");
        match guard::acquire(&path, &p.home) {
            guard::Verdict::Acquired => Some(path),
            guard::Verdict::Running(info) => return Err(format!("いまのランチャーが動いています (pid {})。\nいまのランチャーを［終了］してから、もう一度試してください。", info.pid)),
        }
    } else { None };
    match guard::acquire(&p.lock_file(), &p.home) {
        guard::Verdict::Acquired => {}
        guard::Verdict::Running(info) => {
            return Err(format!("ランチャーはもう動いています (pid {})。\n画面のどこかにバーが出ています。", info.pid));
        }
    }
    let restart = opts.trial && std::env::var("BTL_TRIAL_NO_RESTART").is_err();
    let result = run_inner(p.clone(), opts);
    guard::release(&p.lock_file());
    if let Some(l) = real_lock { guard::release(&l); }
    // 試しが終わったら、いまのランチャーを起動し直す
    if restart {
        if let Some(h) = python_home.filter(|h| h.join("Start.vbs").is_file()) {
            let mut cmd = std::process::Command::new("wscript.exe");
            cmd.arg(h.join("Start.vbs")).current_dir(&h);
            launcher::process::detach(&mut cmd);
            let _ = cmd.spawn();
        }
    }
    result
}

fn run_inner(p: Placement, opts: Options) -> Result<(), String> {
    let early = Trace::new(&p.logs_dir(), "", VERSION);
    early.log("INFO", "start", &format!("起動します: ホーム {} / ローカル {} / 試し {} / 共有につながらない {}", p.home.display(), p.local.display(), opts.trial, opts.offline));
    let s = Settings::open(&p.settings_db()).map_err(|e| format!("設定DB を開けません: {e}"))?;
    let _ = s.backup(&p);
    let dist = distribution::load_settings(&p.distribution_settings()).unwrap_or_default();
    let _ = s.seed_from_distribution(&dist.tools, &p.home);
    let log_dir = if opts.trial { String::new() } else {
        let own = s.get_pc_setting("log_dir").unwrap_or_default();
        if own.trim().is_empty() { dist.log_dir.clone() } else { own }
    };
    let tr = Trace::new(&p.logs_dir(), &log_dir, VERSION);
    let master_text = {
        let own = s.get_pc_setting(sync::MASTER_KEY).unwrap_or_default();
        if own.trim().is_empty() && !opts.trial { dist.tool_master.clone() } else { own }
    };
    if opts.offline { let _ = launcher::swaps::reapply(&s); }
    let synced = if opts.offline { SyncResult { state: sync::State::Unreachable, problem: "共有フォルダーにつながらないので、前に読んだ内容で並べています".into(), ..Default::default() } }
                 else { sync::sync(&s, &p.home, &master_text) };
    let mut tools = s.all_tools(false).unwrap_or_default();
    tools.sort_by_key(|t| (t.order_no, t.display_name.clone()));
    tr.event(&Event { kind: "ランチャー起動".into(), result: trace::OK.into(),
                      detail: format!("Rust 版 {VERSION}{}{}", if opts.trial { " (試し)" } else { "" }, if opts.offline { " (共有につながらない)" } else { "" }), ..Default::default() });
    drop(s);

    let bar = BarWindow::new().map_err(|e| e.to_string())?;
    let title = format!("{NAME} v{VERSION}{}", if opts.trial { "  【試し・写しで動いています】" } else { "" });
    bar.set_window_title(title.into());
    bar.set_version(format!("v{VERSION}").into());
    let app: Shared = Rc::new(RefCell::new(App {
        p, trial: opts.trial, offline: opts.offline, trace: tr, tools, states: BTreeMap::new(), sessions: BTreeMap::new(),
        blocked: BTreeMap::new(), launcher_mark: false, selected: String::new(), engaged: false, detail: String::new(), incident: String::new(),
        last_sync: synced, newer: None, settings_open: false, closing: false, bar: bar.as_weak(), progress: None, progress_for: String::new(),
        progress_hidden: false, password_ok: false, refused: BTreeSet::new(), last_place: None, manual_place: None, waiting: BTreeMap::new(),
    }));
    {
        let mut a = app.borrow_mut();
        a.selected = a.pc_setting("bar_selected");
        if a.trial {
            a.detail = format!("試しの起動です。写しで動いています:\n  設定DB: {}\n  ホーム: {}\n本物の設定DB・ツール管理マスタには書きません。", a.p.settings_db().display(), a.p.home.display());
        }
        if matches!(a.last_sync.state, sync::State::Unreachable | sync::State::Error) {
            a.detail = format!("{}ツール管理マスタ: {}", if a.detail.is_empty() { String::new() } else { format!("{}\n\n", a.detail) }, a.last_sync.describe());
        }
    }
    wire_bar(&app, &bar);
    app.borrow().trace.log("INFO", "start", &format!("マスタ: {} / ツール {} 個", app.borrow().last_sync.describe(), app.borrow().tools.len()));
    refresh_bar(&app);
    bar.show().map_err(|e| e.to_string())?;
    app.borrow().trace.log("INFO", "start", "バーを出しました");
    adopt_running(&app);
    native::hide_from_taskbar(bar.window());
    place_bar(&app, true);
    // 大きさが決まってから、もう一度置く (右端の版と終了が画面の外に出ないように)
    Timer::single_shot(Duration::from_millis(300), { let app = app.clone(); move || place_bar(&app, true) });
    let _timers = start_timers(&app);
    bar.window().on_close_requested({
        let app = app.clone();
        move || { request_quit(&app); slint::CloseRequestResponse::KeepWindowShown }
    });
    slint::run_event_loop_until_quit().map_err(|e| e.to_string())?;
    Ok(())
}

// ------------------------------------------------------------------ バー
fn wire_bar(app: &Shared, bar: &BarWindow) {
    bar.on_tool_clicked({ let app = app.clone(); move |id| on_tool(&app, id.as_str()) });
    bar.on_picked({
        let app = app.clone();
        move |id| {
            let mut a = app.borrow_mut();
            a.selected = id.to_string();
            if let Some(s) = a.settings() { let _ = s.set_pc_setting("bar_selected", id.as_str()); }
            drop(a);
            refresh_bar(&app);
        }
    });
    bar.on_open_clicked({ let app = app.clone(); move || { let id = app.borrow().selected.clone(); if !id.is_empty() { on_tool(&app, &id); } } });
    bar.on_stop_one({ let app = app.clone(); move |id| {
        // いまと同じく、止める前に確かめる (ほかのツールとランチャーはそのまま)
        let name = app.borrow().name_of(id.as_str());
        let app2 = app.clone();
        let id = id.to_string();
        message(&app, NAME, &format!("{name} を終了しますか?\n\nほかのツールやランチャーはそのまま使えます。"), &["いいえ", "はい"], -1, move |i| {
            if i == 1 { stop_tool(&app2, &id, false); }
        });
    } });
    bar.on_stop_all({
        let app = app.clone();
        move || { for id in app.borrow().running_ids() { stop_tool(&app, &id, false); } }
    });
    bar.on_detail_clicked({ let app = app.clone(); move || show_detail(&app) });
    bar.on_settings_clicked({ let app = app.clone(); move || open_settings(&app) });
    bar.on_version_clicked({ let app = app.clone(); move || show_version(&app) });
    bar.on_quit_clicked({ let app = app.clone(); move || request_quit(&app) });
}

/// バーを描き直す (ボタン・状態の文・幅)
pub fn refresh_bar(app: &Shared) {
    let a = app.borrow();
    let Some(bar) = a.bar.upgrade() else { return };
    let item = |t: &Tool| -> BarTool {
        let state = if a.blocked.contains_key(&t.app_id) { "blocked" }
            else { match a.states.get(&t.app_id) {
                Some(ToolState::Running) => "running",
                Some(ToolState::Starting(_)) | Some(ToolState::Stopping) => "busy",
                _ if t.start_command.trim().is_empty() => "unset",
                _ => "idle",
            } };
        BarTool { app_id: t.app_id.clone().into(), name: (if t.display_name.is_empty() { &t.app_id } else { &t.display_name }).clone().into(), state: state.into() }
    };
    let all: Vec<BarTool> = a.tools.iter().map(item).collect();
    let select_over = a.pc_setting("bar_select_over").trim().parse::<i32>().unwrap_or(DEFAULT_SELECT_OVER).max(0);
    let select_mode = select_over > 0 && all.len() as i32 > select_over;
    bar.set_select_mode(select_mode);
    if select_mode {
        bar.set_all_tools(model(all.clone()));
        let name = a.tools.iter().find(|t| t.app_id == a.selected).map(|t| t.display_name.clone()).unwrap_or_default();
        bar.set_selected_name(name.into());
        bar.set_tools(model(vec![]));
        bar.set_hidden_tools(model(vec![]));
    } else {
        let scale = bar.window().scale_factor();
        let (_, _, ww, _) = screen::work_area();
        let names: Vec<String> = all.iter().map(|t| t.name.to_string()).collect();
        let fit = screen::tools_that_fit(&names, ww as f32 / scale);
        bar.set_status_width(screen::status_width(ww as f32 / scale));
        bar.set_tools(model(all[..fit.min(all.len())].to_vec()));
        bar.set_hidden_tools(model(all[fit.min(all.len())..].to_vec()));
    }
    let running: Vec<BarTool> = all.iter().filter(|t| t.state == "running").cloned().collect();
    bar.set_running_tools(model(running.clone()));
    // 状態の文
    let starting: Vec<String> = a.states.iter().filter_map(|(id, s)| match s { ToolState::Starting(t0) => Some(format!("{}: 起動しています ({}秒)", a.name_of(id), t0.elapsed().as_secs())), _ => None }).collect();
    let stopping: Vec<String> = a.states.iter().filter_map(|(id, s)| if matches!(s, ToolState::Stopping) { Some(format!("{} を終了しています", a.name_of(id))) } else { None }).collect();
    let errors: Vec<String> = a.states.iter().filter_map(|(id, s)| match s { ToolState::Error(m) => Some(format!("{}: {m}", a.name_of(id))), _ => None }).collect();
    let (state, text) = if !starting.is_empty() { ("starting", starting.join("、")) }
        else if !stopping.is_empty() { ("stopping", stopping.join("、")) }
        else if !running.is_empty() { ("running", format!("動作中：{}", running.iter().map(|t| t.name.to_string()).collect::<Vec<_>>().join("、"))) }
        else if let Some(e) = errors.first() { ("error", e.clone()) }
        else if a.trial { ("idle", "試し: 写しで動いています".to_string()) }
        else { ("idle", "起動していません".to_string()) };
    bar.set_state(state.into());
    bar.set_status_text(text.clone().into());
    bar.set_status_full(if a.detail.is_empty() { text.into() } else { format!("{text}\n\n{}", a.detail).into() });
    bar.set_has_detail(!a.detail.is_empty() || !a.incident.is_empty());
    bar.set_newer(a.newer.is_some());
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// バーを置く。ツールを使っているかで位置が変わる (起動時は中央・使用時は左下。設定で選ぶ)。
/// 利用者が手で動かした位置は、次にツールを起動・停止するまで残す
pub fn place_bar(app: &Shared, force: bool) {
    let mut a = app.borrow_mut();
    let Some(bar) = a.bar.upgrade() else { return };
    if a.settings_open {
        return; // 設定画面を開いている間は、設定画面の下に寄せてある
    }
    let active = a.engaged && (!a.running_ids().is_empty() || !a.busy_ids().is_empty());
    let dist = distribution::load_settings(&a.p.distribution_settings()).unwrap_or_default();
    let anchor = if active {
        let own = a.pc_setting("bar_position_active");
        if !own.is_empty() { own } else if !dist.bar_position_active.is_empty() { dist.bar_position_active } else { "bottom_left".into() }
    } else {
        let own = a.pc_setting("bar_position_idle");
        if !own.is_empty() { own } else if !dist.bar_position_idle.is_empty() { dist.bar_position_idle } else { "center".into() }
    };
    let pos = bar.window().position();
    if !force {
        // 置いた直後の位置 (Windows が枠の分ずらして返す) を覚える。それと違えば、利用者が手で動かした
        match a.last_place {
            None => { a.last_place = Some((pos.x, pos.y)); return; }
            Some(last) if (pos.x, pos.y) != last => { a.manual_place = Some((pos.x, pos.y)); a.last_place = Some((pos.x, pos.y)); return; }
            _ => return,
        }
    }
    a.manual_place = None;
    let size = bar.window().size();
    let area = screen::work_area();
    let scale = bar.window().scale_factor();
    let outer = native::outer_height(bar.window());
    let (mut x, mut y) = screen::anchor_position(&anchor, size.width as i32, outer.max(size.height as i32), area, (BOTTOM_MARGIN as f32 * scale) as i32 - BOTTOM_MARGIN, (EDGE_MARGIN as f32 * scale) as i32);
    // 画面の外に出さない (右端の版と終了がいつも見える)
    x = x.clamp(area.0, (area.0 + area.2 - size.width as i32).max(area.0));
    y = y.clamp(area.1, (area.1 + area.3 - outer).max(area.1));
    a.trace.log("INFO", "bar", &format!("バーを置きました: {anchor} ({x}, {y}) 大きさ {}x{} 作業領域 {:?} 拡大率 {scale}", size.width, size.height, area));
    bar.window().set_position(slint::PhysicalPosition::new(x, y));
    a.last_place = None;
}

// ------------------------------------------------------------------ ツールの起動・停止
fn on_tool(app: &Shared, app_id: &str) {
    let (tool, blocked, state, admin_mark) = {
        let a = app.borrow();
        (a.tool(app_id), a.blocked.get(app_id).cloned(), a.states.get(app_id).cloned(), a.password_ok)
    };
    let Some(tool) = tool else { return };
    if let Some(why) = blocked {
        let _ = admin_mark;
        message(app, NAME, &format!("{} は更新中です ({why})。\n更新が終わるまで起動できません。管理者が［設定］の「更新中のツール」で［更新を終える］を押すと使えます。", tool.display_name), &["OK"], -1, |_| {});
        return;
    }
    if tool.start_command.trim().is_empty() {
        message(app, NAME, &format!("{} の起動ファイルが設定されていません。［設定］で起動ファイルを選んでください。", tool.display_name), &["OK"], -1, |_| {});
        return;
    }
    match state {
        Some(ToolState::Running) => {
            // 動いているツール: 起動し直さず、その画面を前に出す
            let a = app.borrow();
            if let Some(sess) = a.sessions.get(app_id) {
                if let Some(id) = &sess.identity {
                    if id.still_same() { browser::bring_to_front(id.pid); return; }
                }
            }
            let rec = runstate::read_all(&a.p.running_state()).get(app_id).cloned();
            if let Some(r) = rec {
                if !r.url.is_empty() && tool.ui_mode != "app" && !(tool.contract == Contract::V1 && tool.launch_mode != "browser") {
                    drop(a);
                    open_screen(app, app_id, &r.url);
                    return;
                }
                if r.pid != 0 { browser::bring_to_front(r.pid); }
            }
        }
        Some(ToolState::Starting(_)) | Some(ToolState::Stopping) => {}
        _ => start_tool(app, tool),
    }
}

fn start_tool(app: &Shared, tool: Tool) {
    let app_id = tool.app_id.clone();
    {
        let mut a = app.borrow_mut();
        a.states.insert(app_id.clone(), ToolState::Starting(Instant::now()));
        a.engaged = true;
        a.progress_hidden = false;
    }
    refresh_bar(app);
    place_bar(app, true);
    show_progress_soon(app, &app_id);
    let (p, tr) = { let a = app.borrow(); (a.p.clone(), a.trace.clone()) };
    let weak = app.borrow().bar.clone();
    let handle = AppHandle::new(app);
    let weak2 = weak.clone();
    let handle2 = handle.clone();
    std::thread::spawn(move || {
        let id = tool.app_id.clone();
        let mut on_progress = |w: &launcher::contract::Waiting| {
            let (msg, limit, id) = (w.message.clone(), w.limit, id.clone());
            let h = handle2.clone();
            let _ = weak2.upgrade_in_event_loop(move |_| {
                let Some(app) = h.get() else { return };
                app.borrow_mut().waiting.insert(id, (msg, limit));
                update_progress(&app);
            });
        };
        let result = tools::start_with(&p, &tr, &tool, START_TIMEOUT, &mut on_progress);
        let _ = weak.upgrade_in_event_loop(move |_| {
            let Some(app) = handle.get() else { return };
            finish_start(&app, &tool, result);
        });
    });
}

fn finish_start(app: &Shared, tool: &Tool, result: launcher::Result<tools::Started>) {
    let app_id = tool.app_id.clone();
    close_progress(app, &app_id);
    app.borrow_mut().waiting.remove(&app_id);
    match result {
        Ok(s) if s.ok => {
            app.borrow_mut().states.insert(app_id.clone(), ToolState::Running);
            let opens_browser = if tool.contract == Contract::V1 { tool.launch_mode == "browser" } else { tool.ui_mode != "app" };
            if opens_browser && !s.url.is_empty() {
                open_screen(app, &app_id, &s.url);
            } else if s.pid != 0 {
                browser::bring_to_front(s.pid);
            }
        }
        Ok(s) => {
            app.borrow_mut().states.insert(app_id.clone(), ToolState::Error(format!("起動できませんでした ({})", s.message)));
            app.borrow_mut().incident = format!("{} の起動に失敗: {}", tool.display_name, s.message);
            if s.still_running != 0 {
                // 窓も ready も出ないが、プロセスは動いている: 止めるかを利用者に聞く (勝手に落とさない)
                let app2 = app.clone();
                let t = tool.clone();
                message(app, NAME, &format!("{}\n\nツールのプロセスは動いたままです。止めますか?", s.message), &["そのままにする", "止める"], 1, move |i| {
                    if i == 1 { app2.borrow_mut().states.insert(t.app_id.clone(), ToolState::Running); stop_tool(&app2, &t.app_id, true); }
                });
            } else {
                message(app, NAME, &format!("{} を起動できませんでした。\n{}", tool.display_name, s.message), &["OK"], -1, |_| {});
            }
        }
        Err(e) => {
            app.borrow_mut().states.insert(app_id.clone(), ToolState::Error(e.to_string()));
        }
    }
    refresh_bar(app);
    place_bar(app, true);
}

/// ツールの画面を開く (専用プロファイルのブラウザー。無ければ既定のブラウザー)
fn open_screen(app: &Shared, app_id: &str, url: &str) {
    let mut a = app.borrow_mut();
    let cfg = BrowserConfig::load(&a.p.config_file());
    let existing = a.sessions.get(app_id).and_then(|s| s.identity.clone());
    let sess = browser::open(&a.p, &cfg, app_id, url, existing.as_ref(), None, &browser::open_with_default_browser);
    if !sess.note.is_empty() {
        a.detail = format!("{}: {}", a.name_of(app_id), sess.note);
    }
    a.sessions.insert(app_id.to_string(), sess);
}

fn close_screen(app: &Shared, app_id: &str) {
    let sess = app.borrow_mut().sessions.remove(app_id);
    if let Some(id) = sess.and_then(|s| s.identity) {
        std::thread::spawn(move || { browser::close(&id, Duration::from_secs(3)); });
    }
}

pub fn stop_tool(app: &Shared, app_id: &str, force: bool) {
    let Some(tool) = app.borrow().tool(app_id) else { return };
    app.borrow_mut().states.insert(app_id.to_string(), ToolState::Stopping);
    refresh_bar(app);
    // 止める順: 契約 v1・ツールの入口 (launcher_stop.bat) があるときは「止める → 止まったら画面を閉じる」(§6)。
    // ほかは いまと同じ「画面を閉じる → 止める」
    let stop_first = tool.contract == Contract::V1 || legacy::Entries::find(&tool).stop.is_some();
    if !stop_first {
        close_screen(app, app_id);
    }
    let (p, tr) = { let a = app.borrow(); (a.p.clone(), a.trace.clone()) };
    let weak = app.borrow().bar.clone();
    let handle = AppHandle::new(app);
    std::thread::spawn(move || {
        let r = tools::stop(&p, &tr, &tool, force);
        let _ = weak.upgrade_in_event_loop(move |_| {
            let Some(app) = handle.get() else { return };
            let id = tool.app_id.clone();
            match r {
                Ok(s) if s.stopped => {
                    if stop_first { close_screen(&app, &id); }
                    app.borrow_mut().states.remove(&id);
                }
                Ok(s) if s.refused => {
                    app.borrow_mut().states.insert(id.clone(), ToolState::Running);
                    let app2 = app.clone();
                    message(&app, NAME, &format!("{} を止めませんでした。\n{}\n\n実行中の処理を中断して、強制終了しますか? (保存していない内容や途中の処理は失われます)", tool.display_name, s.reason), &["止めない", "強制終了"], 1, move |i| {
                        if i == 1 { stop_tool(&app2, &id, true); }
                    });
                }
                Ok(s) => {
                    app.borrow_mut().states.insert(id.clone(), ToolState::Error(format!("止められませんでした ({})", s.reason)));
                    app.borrow_mut().incident = format!("{} を止められませんでした: {}", tool.display_name, s.reason);
                }
                Err(e) => { app.borrow_mut().states.insert(id.clone(), ToolState::Error(e.to_string())); }
            }
            refresh_bar(&app);
            place_bar(&app, true);
        });
    });
}

/// 前から動いているツールを引き継ぐ (二重に起動しない)。バーを出してから、裏で確かめる
fn adopt_running(app: &Shared) {
    let (p, list) = { let a = app.borrow(); (a.p.clone(), a.tools.clone()) };
    let weak = app.borrow().bar.clone();
    let handle = AppHandle::new(app);
    std::thread::spawn(move || {
        let found = tools::adopt(&p, &list).unwrap_or_default();
        let _ = weak.upgrade_in_event_loop(move |_| {
            let Some(app) = handle.get() else { return };
            app.borrow().trace.log("INFO", "start", &format!("引き継ぎを確かめました: {}", if found.is_empty() { "なし".to_string() } else { found.join("、") }));
            for id in found {
                if app.borrow().states.get(&id).is_none() {
                    app.borrow_mut().states.insert(id, ToolState::Running);
                    app.borrow_mut().engaged = true;
                }
            }
            refresh_bar(&app);
            place_bar(&app, true);
        });
    });
}

// ------------------------------------------------------------------ 起動中の窓
fn show_progress_soon(app: &Shared, app_id: &str) {
    let app2 = app.clone();
    let id = app_id.to_string();
    Timer::single_shot(Duration::from_millis(400), move || {
        let still = matches!(app2.borrow().states.get(&id), Some(ToolState::Starting(_)));
        if !still || app2.borrow().progress_hidden || app2.borrow().progress.is_some() { return; }
        let Ok(w) = ProgressWindow::new() else { return };
        let name = app2.borrow().name_of(&id);
        w.set_heading(format!("{name}を起動しています").into());
        w.on_hide_clicked({ let app3 = app2.clone(); move || { let mut a = app3.borrow_mut(); a.progress_hidden = true; if let Some(p) = a.progress.take() { let _ = p.hide(); } } });
        let _ = w.show();
        if let Some(bar) = app2.borrow().bar.upgrade() {
            native::set_owner(w.window(), bar.window());
            // バーの上 (重ならない所) に出す
            let bp = bar.window().position();
            let (ax, ay, aw, ah) = screen::work_area();
            let sz = w.window().size();
            let x = (ax + (aw - sz.width as i32) / 2).max(ax);
            let mut y = ay + (ah - sz.height as i32) / 2;
            if y + sz.height as i32 + 40 > bp.y && y < bp.y + 80 { y = (bp.y - sz.height as i32 - 60).max(ay); }
            w.window().set_position(slint::PhysicalPosition::new(x, y));
        }
        let mut a = app2.borrow_mut();
        a.progress = Some(w);
        a.progress_for = id.clone();
        drop(a);
        update_progress(&app2);
    });
}

fn update_progress(app: &Shared) {
    let a = app.borrow();
    let Some(w) = &a.progress else { return };
    let id = a.progress_for.clone();
    let Some(ToolState::Starting(t0)) = a.states.get(&id).cloned() else { return };
    let name = a.name_of(&id);
    let tool = a.tool(&id);
    let secs = t0.elapsed().as_secs();
    let browser_step = tool.as_ref().map(|t| if t.contract == Contract::V1 { t.launch_mode == "browser" } else { t.ui_mode != "app" }).unwrap_or(true);
    let mut labels = vec![format!("{name}の起動ファイルを実行する"), format!("{name}の準備ができるのを待つ")];
    if browser_step { labels.push(format!("{name}の画面を開く")); }
    let active = if secs < 1 && !a.waiting.contains_key(&id) { 0 } else { 1 };
    let steps: Vec<Step> = labels.iter().enumerate().map(|(i, l)| Step { label: l.clone().into(), state: (if i < active { "done" } else if i == active { "active" } else { "pending" }).into() }).collect();
    w.set_steps(model(steps));
    // 進み具合の知らせが届いていれば、その文と、延びた待つ上限を出す (実際の時間に合わせる)
    let (note, limit) = a.waiting.get(&id).cloned().unwrap_or((String::new(), START_TIMEOUT));
    w.set_note(note.into());
    w.set_elapsed(format!("{secs}秒 (最大{}秒まで待ちます)", limit.as_secs()).into());
}

fn close_progress(app: &Shared, app_id: &str) {
    let mut a = app.borrow_mut();
    if a.progress_for == app_id {
        if let Some(p) = a.progress.take() { let _ = p.hide(); }
        a.progress_for.clear();
    }
}

// ------------------------------------------------------------------ 見回り (生死・更新の印・新しい版)
fn start_timers(app: &Shared) -> Vec<Timer> {
    let mut timers = Vec::new();
    // 1秒ごと: 状態の文の秒と起動中の窓
    let t1 = Timer::default();
    t1.start(TimerMode::Repeated, Duration::from_secs(1), { let app = app.clone(); move || {
        if app.borrow().states.values().any(|s| matches!(s, ToolState::Starting(_))) { refresh_bar(&app); update_progress(&app); }
        place_bar(&app, false);
    } });
    timers.push(t1);
    // 5秒ごと: 動いているツールが生きているか (閉じたツールにすぐ気づく)
    let t2 = Timer::default();
    t2.start(TimerMode::Repeated, Duration::from_secs(5), { let app = app.clone(); move || poll_health(&app) });
    timers.push(t2);
    // 30秒ごと: 更新の印 (全 PC で止める・ランチャーの更新)
    let t3 = Timer::default();
    t3.start(TimerMode::Repeated, Duration::from_secs(30), { let app = app.clone(); move || poll_marks(&app) });
    timers.push(t3);
    poll_marks(app);
    // 10分ごと: 新しい版 (current.txt)。勝手には閉じない
    let t4 = Timer::default();
    t4.start(TimerMode::Repeated, Duration::from_secs(600), { let app = app.clone(); move || {
        let n = { let a = app.borrow(); if a.trial { None } else { deploy::newer_version(&a.p, VERSION) } };
        app.borrow_mut().newer = n;
        refresh_bar(&app);
    } });
    timers.push(t4);
    timers
}

fn poll_health(app: &Shared) {
    let (p, list) = {
        let a = app.borrow();
        let ids = a.running_ids();
        (a.p.clone(), a.tools.iter().filter(|t| ids.contains(&t.app_id)).cloned().collect::<Vec<_>>())
    };
    if list.is_empty() { return; }
    let weak = app.borrow().bar.clone();
    let handle = AppHandle::new(app);
    std::thread::spawn(move || {
        let records = runstate::read_all(&p.running_state());
        let dead: Vec<String> = list.iter().filter(|t| {
            if t.contract == Contract::V1 {
                launcher::contract::status(&launcher::contract::Spec::from_tool(t)).code == Some(1)
            } else {
                let c = legacy::check(t, records.get(&t.app_id));
                c.state == legacy::State::Stopped
            }
        }).map(|t| t.app_id.clone()).collect();
        if dead.is_empty() { return; }
        let _ = weak.upgrade_in_event_loop(move |_| {
            let Some(app) = handle.get() else { return };
            for id in dead {
                if !matches!(app.borrow().states.get(&id), Some(ToolState::Running)) { continue; }
                app.borrow_mut().states.remove(&id);
                close_screen(&app, &id);
                let p = app.borrow().p.clone();
                let _ = runstate::remove(&p.running_state(), &id);
            }
            refresh_bar(&app);
            place_bar(&app, true);
        });
    });
}

fn poll_marks(app: &Shared) {
    let (master, list) = { let a = app.borrow(); (a.master_path(), a.tools.clone()) };
    let Some(master) = master else { return };
    let weak = app.borrow().bar.clone();
    let handle = AppHandle::new(app);
    std::thread::spawn(move || {
        let Ok(marks) = fleet::under_maintenance(&master) else { return };
        let force: Vec<String> = list.iter().filter(|t| marks_for_tool(&marks, t).is_some()).filter(|t| fleet::take_force_request(&master, &marks_for_tool(&marks, t).unwrap()).unwrap_or(false)).map(|t| t.app_id.clone()).collect();
        let _ = weak.upgrade_in_event_loop(move |_| {
            let Some(app) = handle.get() else { return };
            apply_marks(&app, &master, &marks, &force);
        });
    });
}

/// そのツールにあたる印 (アプリID か、起動ファイルの道が同じ)
fn marks_for_tool(marks: &BTreeMap<String, fleet::Mark>, t: &Tool) -> Option<String> {
    if marks.contains_key(&t.app_id) { return Some(t.app_id.clone()); }
    let mine = fleet::normalize(&t.start_command);
    marks.iter().find(|(k, m)| k.as_str() != fleet::LAUNCHER_MARK && !m.start_command.is_empty()
        && launcher::master::MasterTool { start_command: m.start_command.clone(), ..Default::default() }.candidates().iter().any(|c| fleet::normalize(c) == mine))
        .map(|(k, _)| k.clone())
}

fn apply_marks(app: &Shared, master: &Path, marks: &BTreeMap<String, fleet::Mark>, force: &[String]) {
    let list = app.borrow().tools.clone();
    let mut blocked = BTreeMap::new();
    for t in &list {
        if let Some(k) = marks_for_tool(marks, t) {
            let m = &marks[&k];
            blocked.insert(t.app_id.clone(), format!("{} から・{}", &m.started_at.get(..16).unwrap_or(&m.started_at), m.started_by));
            let state = app.borrow().states.get(&t.app_id).cloned();
            let reported = fleet::my_report(master, &k).ok().flatten();
            match state {
                Some(ToolState::Running) => {
                    let forced = force.contains(&t.app_id);
                    if reported.as_ref().map(|r| r.state != fleet::BUSY).unwrap_or(true) || forced {
                        let _ = fleet::report(master, &k, fleet::WAITING, "止めています");
                        stop_for_update(app, t.clone(), master.to_path_buf(), k.clone(), forced);
                    }
                }
                None | Some(ToolState::Idle) | Some(ToolState::Error(_)) => {
                    if reported.is_none() { let _ = fleet::report(master, &k, fleet::NOT_RUNNING, ""); }
                }
                _ => {}
            }
        }
    }
    let launcher_mark = marks.contains_key(fleet::LAUNCHER_MARK);
    let was = app.borrow().launcher_mark;
    {
        let mut a = app.borrow_mut();
        a.blocked = blocked;
        a.launcher_mark = launcher_mark;
    }
    refresh_bar(app);
    if launcher_mark && !was && !app.borrow().trial {
        close_for_update(app, master);
    }
}

fn stop_for_update(app: &Shared, tool: Tool, master: PathBuf, key: String, force: bool) {
    let (p, tr) = { let a = app.borrow(); (a.p.clone(), a.trace.clone()) };
    app.borrow_mut().states.insert(tool.app_id.clone(), ToolState::Stopping);
    let weak = app.borrow().bar.clone();
    let handle = AppHandle::new(app);
    std::thread::spawn(move || {
        let r = tools::stop(&p, &tr, &tool, force);
        let (state, msg) = match &r {
            Ok(s) if s.stopped => (fleet::STOPPED, String::new()),
            Ok(s) if s.refused => (fleet::BUSY, s.reason.clone()),
            Ok(s) => (fleet::FAILED, s.reason.clone()),
            Err(e) => (fleet::FAILED, e.to_string()),
        };
        let _ = fleet::report(&master, &key, state, &msg);
        let _ = weak.upgrade_in_event_loop(move |_| {
            let Some(app) = handle.get() else { return };
            if state == fleet::STOPPED {
                close_screen(&app, &tool.app_id);
                app.borrow_mut().states.remove(&tool.app_id);
            } else {
                app.borrow_mut().states.insert(tool.app_id.clone(), ToolState::Running);
                if state == fleet::BUSY {
                    app.borrow_mut().detail = format!("{} は管理者が更新のため止めようとしていますが、処理中のため待っています ({msg})。処理が終わったら［ツール停止］で止めてください。", tool.display_name);
                }
            }
            refresh_bar(&app);
        });
    });
}

/// ランチャーの更新の印: 待ち番を起こしてから閉じる (設定画面を開いているときは待つ)
fn close_for_update(app: &Shared, master: &Path) {
    if app.borrow().settings_open {
        let _ = fleet::report(master, fleet::LAUNCHER_MARK, fleet::WAITING, "［設定］を開いているので、閉じるのを待っています");
        return;
    }
    let p = app.borrow().p.clone();
    let waiter_src = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(if cfg!(windows) { "launcher-waiter.exe" } else { "launcher-waiter" })));
    let started = waiter_src.filter(|w| w.is_file()).map(|w| {
        // 待ち番はローカルへ写して動かす (更新の途中の共有フォルダーのファイルを使わない)
        let local = p.local_dir("runtime").join(w.file_name().unwrap());
        let _ = std::fs::copy(&w, &local);
        // 新しいランチャーは app\Start.vbs から起動する (ホームの Start.vbs はいまの Python 版のもの)
        let start_vbs = if p.home.join("app").join("Start.vbs").is_file() { p.home.join("app").join("Start.vbs") } else { p.home.join("Start.vbs") };
        let command = serde_json::to_string(&vec!["wscript.exe".to_string(), start_vbs.to_string_lossy().into_owned()]).unwrap();
        let mut cmd = std::process::Command::new(&local);
        cmd.args(["--master", &master.to_string_lossy(), "--command", &command, "--pid-file", &p.local_dir("runtime").join("waiter.pid").to_string_lossy()]);
        launcher::process::detach(&mut cmd);
        cmd.spawn().is_ok()
    }).unwrap_or(false);
    let _ = fleet::report(master, fleet::LAUNCHER_MARK, fleet::CLOSED, if started { "閉じました (更新が終わると起動し直します)" } else { "閉じました (待ち番を起こせませんでした。手で起動してください)" });
    app.borrow().trace.event(&Event { kind: "ランチャーの更新のため閉じる".into(), result: trace::INFO.into(), ..Default::default() });
    let _ = slint::quit_event_loop();
}

// ------------------------------------------------------------------ 終了・詳細・版・設定
fn request_quit(app: &Shared) {
    if app.borrow().settings_open {
        if let Some(w) = settings_ctl::current() { native::raise(w.window()); }
        return;
    }
    let running: Vec<String> = { let a = app.borrow(); a.running_ids().iter().map(|i| a.name_of(i)).collect() };
    let starting: Vec<String> = { let a = app.borrow(); a.states.iter().filter(|(_, s)| matches!(s, ToolState::Starting(_))).map(|(i, _)| a.name_of(i)).collect() };
    if running.is_empty() && starting.is_empty() {
        app.borrow().trace.event(&Event { kind: "ランチャー終了".into(), result: trace::INFO.into(), ..Default::default() });
        let _ = slint::quit_event_loop();
        return;
    }
    let mut lines = Vec::new();
    if !running.is_empty() { lines.push(format!("動いているツール: {}", running.join("、"))); }
    if !starting.is_empty() { lines.push(format!("起動中のツール: {}", starting.join("、"))); }
    let text = format!("{}\n\n「ツールも終了」… ツールも終了してからランチャーを閉じる\n「ランチャーだけ閉じる」… ツールは動かしたまま閉じる (画面もそのまま使えます。次に起動したとき引き継ぎます)", lines.join("\n"));
    let app2 = app.clone();
    message(app, NAME, &text, &["キャンセル", "ランチャーだけ閉じる", "ツールも終了"], -1, move |i| match i {
        1 => { app2.borrow().trace.event(&Event { kind: "ランチャー終了".into(), result: trace::INFO.into(), cause: "ツールは動かしたまま".into(), ..Default::default() }); let _ = slint::quit_event_loop(); }
        2 => {
            app2.borrow_mut().closing = true;
            for id in app2.borrow().running_ids() { stop_tool(&app2, &id, false); }
            let app3 = app2.clone();
            let t = Timer::default();
            let deadline = Instant::now() + Duration::from_secs(60);
            t.start(TimerMode::Repeated, Duration::from_millis(500), move || {
                let left = app3.borrow().states.values().any(|s| matches!(s, ToolState::Running | ToolState::Stopping));
                if !left || Instant::now() > deadline { let _ = slint::quit_event_loop(); }
            });
            std::mem::forget(t);
        }
        _ => {}
    });
}

fn show_detail(app: &Shared) {
    let (d, i) = { let a = app.borrow(); (if a.detail.is_empty() { "読んでほしい案内はありません。".into() } else { a.detail.clone() }, a.incident.clone()) };
    let Ok(w) = crate::DetailWindow::new() else { return };
    w.set_detail(d.into());
    w.set_incident(i.into());
    let weak = w.as_weak();
    w.on_close_clicked(move || { if let Some(w) = weak.upgrade() { let _ = w.hide(); } });
    let _ = w.show();
    if let Some(bar) = app.borrow().bar.upgrade() { native::set_owner(w.window(), bar.window()); }
    keep(w);
}

fn show_version(app: &Shared) {
    let a = app.borrow();
    let current = match deploy::read_current(&a.p) { deploy::Current::Version(v) => v, deploy::Current::Python => "python (Python 版)".into(), deploy::Current::Unreadable(why) => format!("読めません ({why})") };
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    let info = format!("動いている版: {VERSION} (Rust 版)\n共有の current.txt: {current}{}\n実行ファイル: {exe}\nホーム: {}\nローカル: {}{}{}",
        a.newer.as_ref().map(|n| format!("  → 新しい版 {n} があります (次に起動すると使います)")).unwrap_or_default(),
        a.p.home.display(), a.p.local.display(), if a.trial { "\n【試し】写しで動いています。本物の設定DB・マスタには書きません" } else { "" },
        if a.offline { "\n共有フォルダーにつながらないので、前の版で起動しています" } else { "" });
    drop(a);
    let Ok(w) = crate::VersionWindow::new() else { return };
    w.set_info(info.into());
    let weak = w.as_weak();
    w.on_close_clicked(move || { if let Some(w) = weak.upgrade() { let _ = w.hide(); } });
    let _ = w.show();
    if let Some(bar) = app.borrow().bar.upgrade() { native::set_owner(w.window(), bar.window()); }
    keep(w);
}

/// ［設定］: 管理者パスワード (1回だけ聞く) → 設定画面
fn open_settings(app: &Shared) {
    if app.borrow().settings_open {
        if let Some(w) = settings_ctl::current() { native::raise(w.window()); }
        return;
    }
    if app.borrow().password_ok {
        settings_ctl::open(app);
        return;
    }
    let path = app.borrow().p.password_file();
    let Ok(w) = PasswordWindow::new() else { return };
    let weak = w.as_weak();
    let app2 = app.clone();
    w.on_ok(move || {
        let Some(w) = weak.upgrade() else { return };
        let text = w.get_value().to_string();
        if distribution::verify_password(&path, &text) {
            app2.borrow_mut().password_ok = true;
            let default_used = distribution::is_default_password_in_use(&path, &text);
            let _ = w.hide();
            settings_ctl::open(&app2);
            if default_used {
                message(&app2, "管理者パスワード", "既定のパスワードのまま使われています。\n既定のパスワードは説明書とプログラムに書いてあり、誰でも読めます。［設定］の「管理者パスワード」で変えてください。", &["あとで"], -1, |_| {});
            }
        } else {
            let state = distribution::password_state(&path);
            w.set_problem(match state { PasswordState::Broken(why) => format!("password.json が壊れているため確かめられません ({why})。配布先フォルダの password.json を直してください").into(), _ => "パスワードが違います".into() });
            w.set_value("".into());
        }
    });
    let weak2 = w.as_weak();
    w.on_cancel(move || { if let Some(w) = weak2.upgrade() { let _ = w.hide(); } });
    let _ = w.show();
    if let Some(bar) = app.borrow().bar.upgrade() { native::set_owner(w.window(), bar.window()); }
    keep(w);
}

/// ツールの並びを設定DB から読み直す (設定画面で保存したあと)
pub fn reload_tools(app: &Shared) {
    let s = app.borrow().settings();
    if let Some(s) = s {
        let mut tools = s.all_tools(false).unwrap_or_default();
        tools.sort_by_key(|t| (t.order_no, t.display_name.clone()));
        app.borrow_mut().tools = tools;
    }
    refresh_bar(app);
}

// ------------------------------------------------------------------ 小さな道具
/// 確かめ・知らせの窓。answered に押したボタンの番号 (閉じたら -1) を渡す
pub fn message(app: &Shared, heading: &str, text: &str, buttons: &[&str], danger: i32, answered: impl Fn(i32) + 'static) {
    let Ok(w) = MessageWindow::new() else { return };
    w.set_heading(heading.into());
    w.set_message(text.into());
    w.set_buttons(model(buttons.iter().map(|b| SharedString::from(*b)).collect()));
    w.set_danger(danger);
    let weak = w.as_weak();
    let answered = Rc::new(answered);
    let a2 = answered.clone();
    w.on_answered(move |i| { if let Some(w) = weak.upgrade() { let _ = w.hide(); } a2(i); });
    let weak2 = w.as_weak();
    w.window().on_close_requested(move || { if weak2.upgrade().is_some() { answered(-1); } slint::CloseRequestResponse::HideWindow });
    let _ = w.show();
    let owner = settings_ctl::current().map(|s| s.as_weak());
    if let Some(s) = owner.and_then(|o| o.upgrade()) { native::set_owner(w.window(), s.window()); }
    else if let Some(bar) = app.borrow().bar.upgrade() { native::set_owner(w.window(), bar.window()); }
    keep(w);
}

thread_local! {
    static KEEP: RefCell<Vec<Box<dyn std::any::Any>>> = RefCell::new(Vec::new());
}

/// 窓を、閉じるまで手放さない
pub fn keep<T: 'static>(w: T) {
    KEEP.with(|k| {
        let mut k = k.borrow_mut();
        if k.len() > 40 { k.drain(..20); }
        k.push(Box::new(w));
    });
}

/// 別のスレッドから画面のスレッドへ戻ったときに、App を取り出す
#[derive(Clone)]
pub struct AppHandle(());

thread_local! {
    static APP: RefCell<Option<Shared>> = RefCell::new(None);
}

impl AppHandle {
    pub fn new(app: &Shared) -> Self {
        APP.with(|a| { if a.borrow().is_none() { *a.borrow_mut() = Some(app.clone()); } });
        AppHandle(())
    }
    pub fn get(&self) -> Option<Shared> {
        APP.with(|a| a.borrow().clone())
    }
}

#[allow(dead_code)]
fn identity_text(id: &Identity) -> String {
    format!("{}", id.pid)
}

#[allow(dead_code)]
fn count<T>(m: &ModelRc<T>) -> usize {
    m.row_count()
}
