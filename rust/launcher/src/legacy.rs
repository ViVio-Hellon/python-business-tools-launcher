//! C2: legacy (いまの方式) のツールの起動・確認・停止・引き継ぎ。**いまの Python 版と同じ順番**。
//!
//! 起動確認 (Python 版 `process_manager.is_running`・`tool_entries`):
//!   1. ツールの入口 `launcher_check.bat` (または `launcher.json` の `check` / `check_url`) があれば、それだけで決める
//!      終了コード 0 = 使える / 2 = 準備中 / それ以外 = 動いていない。最後の1行に URL があればそれを使う
//!   2. 無ければ `/api/health` (アプリIDが合い、`ready` が偽でなければ使える)
//!      `/api/health` の無い Web のツール (アプリIDの書かれた設定も入口も無い) は、そのツールのフォルダーから起動した
//!      プロセスがポートで待ち受けているか (Python 版 `confirms_by_port`)。
//!      応答が無くても、ツールが自分の窓を出していれば動いている
//!   3. どちらも無いツール (窓のアプリなど) は、起動したプロセス (起動時刻で確かめる) が生きているか。
//!      起動ファイル (Start.vbs・start.bat) はツールを起こしてすぐ終わるので、ツールのフォルダーから起動した
//!      プロセスを探して覚える (Python 版 `desktop.related_pids` と同じ決まり)
//!
//! 停止 (Python 版 `process_manager._stop_chain`):
//!   1. ツールの入口 `launcher_stop.bat` があれば、それに任せる (連携契約 v1 §6 の順番: 止める → 0 なら画面を閉じる)
//!   2. 無ければ stop.bat → 停止の API (`POST /api/shutdown`) → PID (起動時刻と実行ファイルで確かめてから)
//!   断られた (処理中) ときは止めずに理由を返す。強制終了は利用者が選んだときだけ

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::placement::Placement;
use crate::process::{self, Identity};
use crate::runstate::{self, Running};
use crate::settings::Tool;
use crate::trace::{self, Event, Trace};
use crate::{http, Result};

pub const CHECK_FILE: &str = "launcher_check.bat";
pub const STOP_FILE: &str = "launcher_stop.bat";
pub const MANIFEST: &str = "launcher.json";
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
pub const STOP_TIMEOUT: Duration = Duration::from_secs(60);
pub const START_TIMEOUT: Duration = Duration::from_secs(90);

/// ツールが用意している入口
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entries {
    pub folder: PathBuf,
    pub check: Option<PathBuf>,
    pub check_url: Option<String>,
    pub stop: Option<PathBuf>,
}

impl Entries {
    pub fn find(tool: &Tool) -> Self {
        let start = tool.start_command.trim().trim_matches('"');
        let folder = Path::new(start).parent().map(Path::to_path_buf).unwrap_or_default();
        let mut e = Entries { folder: folder.clone(), ..Default::default() };
        if start.is_empty() {
            return e;
        }
        let check = folder.join(CHECK_FILE);
        let stop = folder.join(STOP_FILE);
        if check.is_file() {
            e.check = Some(check);
        }
        if stop.is_file() {
            e.stop = Some(stop);
        }
        if let Ok(text) = std::fs::read_to_string(folder.join(MANIFEST)) {
            if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
                let named = |k: &str| -> Option<PathBuf> {
                    let v = m.get(k)?.as_str()?.trim();
                    if v.is_empty() {
                        return None;
                    }
                    let p = if Path::new(v).is_absolute() { PathBuf::from(v) } else { folder.join(v) };
                    p.is_file().then_some(p)
                };
                let url = m.get("check_url").and_then(Value::as_str).map(str::trim).unwrap_or("");
                let url = (url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost")).then(|| url.to_string());
                if let Some(c) = named("check") {
                    e.check = Some(c);
                } else if url.is_some() {
                    e.check = None;
                    e.check_url = url;
                }
                if let Some(s) = named("stop") {
                    e.stop = Some(s);
                }
            }
        }
        e
    }
    pub fn has_check(&self) -> bool {
        self.check.is_some() || self.check_url.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ready,
    Starting,
    Stopped,
    /// 別のアプリがそのポートで答えた
    Other,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct Check {
    pub state: State,
    pub note: String,
    pub code: Option<i32>,
    pub url: String,
    pub pid: u32,
    /// 画面は、ツール自身の窓 (応答ではなく窓で確かめた)。ランチャーはブラウザーを開かない
    pub window: bool,
}

impl Check {
    pub fn alive(&self) -> bool {
        matches!(self.state, State::Ready | State::Starting)
    }
}

/// 入口を実行する。(終了コード, 出力)。時間切れなら終了コードは None (入口とその子を止める)
pub fn run_entry(path: &Path, folder: &Path, args: &[String], timeout: Duration, envs: &[(&str, &str)]) -> (Option<i32>, String) {
    let out = std::env::temp_dir().join(format!("btl_entry_{}_{}.txt", std::process::id(), unique()));
    let child = process::spawn_entry(&path.to_string_lossy(), args, Some(folder), &out, envs);
    let Ok(mut child) = child else {
        let _ = std::fs::remove_file(&out);
        return (None, String::new());
    };
    let deadline = Instant::now() + timeout;
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let pid = child.id();
                for d in process::descendants(pid) {
                    if let Some(id) = Identity::of(d) {
                        process::terminate_verified(&id);
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let bytes = std::fs::read(&out).unwrap_or_default();
    let _ = std::fs::remove_file(&out);
    (code, decode(&bytes))
}

fn unique() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

/// 出力の文字コード: UTF-8 として読めなければ CP932 (日本語の Windows の bat)。CP932 は ASCII 以外を「?」にする
fn decode(bytes: &[u8]) -> String {
    match String::from_utf8(bytes.to_vec()) {
        Ok(s) => s,
        Err(_) => bytes.iter().map(|b| if b.is_ascii() { *b as char } else { '?' }).collect(),
    }
}

/// 答えの行にある、この端末の画面の URL
pub fn local_url_in(text: &str) -> String {
    for start in ["http://127.0.0.1:", "http://localhost:"] {
        if let Some(i) = text.find(start) {
            let rest = &text[i..];
            let end = rest.find(|c: char| c.is_whitespace() || c == ')' || c == '）' || c == '"').unwrap_or(rest.len());
            return rest[..end].to_string();
        }
    }
    String::new()
}

pub fn health_url(tool: &Tool) -> String {
    if !tool.health_url_override.trim().is_empty() {
        return tool.health_url_override.trim().to_string();
    }
    if tool.port <= 0 {
        return String::new();
    }
    let path = if tool.health_path.is_empty() { "/api/health" } else { &tool.health_path };
    format!("http://127.0.0.1:{}{}", tool.port, path)
}

/// `/api/health` に聞く
pub fn probe_health(url: &str, app_id: &str) -> Check {
    let mut c = Check { state: State::Stopped, note: String::new(), code: None, url: String::new(), pid: 0, window: false };
    match http::get(url, Duration::from_secs(3)) {
        Ok(r) if r.status == 200 => match serde_json::from_str::<Value>(&r.body) {
            Ok(Value::Object(m)) => {
                let id = m.get("app_id").and_then(Value::as_str).unwrap_or("");
                c.pid = m.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
                if id == app_id {
                    let ready = m.get("ready").and_then(Value::as_bool).unwrap_or(true);
                    c.state = if ready { State::Ready } else { State::Starting };
                    c.note = m.get("stage").and_then(Value::as_str).unwrap_or("").to_string();
                } else {
                    c.state = State::Other;
                    c.note = format!("別のアプリ ({id}) が答えた");
                }
            }
            _ => c.state = State::Unknown,
        },
        Ok(r) => {
            c.state = State::Starting;
            c.note = format!("HTTP {}", r.status);
        }
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {
            c.state = State::Unknown;
            c.note = "応答が遅い".into();
        }
        Err(_) => {}
    }
    c
}

/// 起動確認 (順番は先頭のコメント)
pub fn check(tool: &Tool, record: Option<&Running>) -> Check {
    let entries = Entries::find(tool);
    if let Some(path) = &entries.check {
        let (code, out) = run_entry(path, &entries.folder, &[], CHECK_TIMEOUT, &[]);
        let note = out.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("").to_string();
        let state = match code {
            None => State::Unknown,
            Some(0) => State::Ready,
            Some(2) => State::Starting,
            Some(_) => State::Stopped,
        };
        return Check { state, url: local_url_in(&note), note, code, pid: 0, window: false };
    }
    if let Some(url) = &entries.check_url {
        return probe_health(url, &tool.app_id);
    }
    if confirms_by_port(tool, &entries) {
        return by_process(process::port_server_in(&entries.folder, tool.port).map(|i| i.pid));
    }
    let url = health_url(tool);
    if !url.is_empty() {
        let c = probe_health(&url, &tool.app_id);
        // 応答が無くても、起動したツールが自分の窓を出している (ポートを使わない窓の版を起こす Start.vbs など)
        let window = record.map(identities).unwrap_or_default().into_iter().find(|i| i.still_same() && !process::is_shell(&i.exe) && process::has_own_window(i.pid));
        return match window {
            Some(w) if c.state == State::Stopped => Check { window: true, ..by_process(Some(w.pid)) },
            _ => c,
        };
    }
    // 確かめる口が無い: 起動したプロセスが同じまま生きているか
    by_process(record_alive(record).then_some(0))
}

fn by_process(pid: Option<u32>) -> Check {
    Check { state: if pid.is_some() { State::Ready } else { State::Stopped }, note: String::new(), code: None, url: String::new(), pid: pid.unwrap_or(0), window: false }
}

/// `/api/health` の無い Web のツールか。入口も、アプリIDの書かれた設定も無い (アプリIDを照らし合わせられない)
fn confirms_by_port(tool: &Tool, entries: &Entries) -> bool {
    if tool.port <= 0 || tool.ui_mode == "app" || !tool.health_url_override.trim().is_empty() || entries.has_check() || entries.stop.is_some()
        || tool.start_command.trim().trim_matches('"').to_lowercase().ends_with(".exe") {
        return false;
    }
    !["app.json", "app_config.json", "settings.json"].iter().any(|n| {
        std::fs::read_to_string(entries.folder.join("config").join(n)).ok()
            .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
            .is_some_and(|v| v.get("app_id").and_then(Value::as_str).is_some_and(|i| !i.trim().is_empty()))
    })
}

/// 確かめる口 (入口・health) の無いツールか。プロセスで見る
fn by_process_only(tool: &Tool) -> bool {
    health_url(tool).is_empty() && !Entries::find(tool).has_check()
}

/// そのツールのフォルダーから起動したプロセス。**このツールだけのフォルダーと言えるときだけ** (ほかのツールや
/// ランチャーのフォルダーと重なる・広すぎるなら空。取り違えて止めないため)
fn own_processes(p: &Placement, tool: &Tool) -> Vec<Identity> {
    let n = |x: &Path| crate::fleet::normalize(&x.to_string_lossy());
    let folder = Entries::find(tool).folder;
    let mine = n(&folder);
    if mine.is_empty() || (n(&p.home) + "/").starts_with(&(mine.clone() + "/")) {
        return vec![];
    }
    let Ok(all) = crate::settings::Settings::open(&p.settings_db()).and_then(|s| s.all_tools(true)) else { return vec![] };
    let shared = all.iter().filter(|t| t.app_id != tool.app_id && !t.start_command.trim().is_empty()).any(|t| {
        let other = n(&Entries::find(t).folder);
        !other.is_empty() && ((other.clone() + "/").starts_with(&(mine.clone() + "/")) || (mine.clone() + "/").starts_with(&(other + "/")))
    });
    if shared { vec![] } else { process::in_folder(&folder) }
}

/// 窓の出ているツール本体 (起動ファイルを動かす wscript・cmd は除く)。Windows 以外 (試験) は窓を見ない
fn with_window(ids: &[Identity]) -> Option<&Identity> {
    ids.iter().filter(|i| !process::is_shell(&i.exe)).find(|i| !cfg!(windows) || process::has_own_window(i.pid))
}

/// 動いているか。確かめる口の無いツールは、記録に無くても、フォルダーから起動した窓があれば動いている
pub fn running(p: &Placement, tool: &Tool, record: Option<&Running>) -> Check {
    let c = check(tool, record);
    if c.alive() || !by_process_only(tool) {
        return c;
    }
    by_process(with_window(&own_processes(p, tool)).map(|i| i.pid))
}

pub fn tool_output_log(p: &Placement, app_id: &str) -> PathBuf {
    p.logs_dir().join(trace::TOOL_ID).join(trace::file_name("ツール出力", &[app_id, &trace::pc_tag()], ".log"))
}

#[derive(Debug, Clone)]
pub struct StartOutcome {
    pub ok: bool,
    /// すでに動いていたので引き継いだ
    pub adopted: bool,
    pub pid: u32,
    pub launch_pid: u32,
    pub url: String,
    pub message: String,
    pub elapsed: f64,
}

/// 起動する。動いていれば引き継ぐ。準備が終わるまで待つ (上限 `timeout`)
pub fn start(p: &Placement, t: &Trace, tool: &Tool, timeout: Duration) -> Result<StartOutcome> {
    let began = Instant::now();
    let records = runstate::read_all(&p.running_state());
    let before = running(p, tool, records.get(&tool.app_id));
    if before.alive() {
        let rec = record_for(tool, &before, None, records.get(&tool.app_id));
        runstate::put(&p.running_state(), rec.clone())?;
        t.event(&ev(tool, "起動 (動いていたので引き継いだ)", trace::OK, "", rec.pid));
        return Ok(StartOutcome { ok: true, adopted: true, pid: rec.pid, launch_pid: rec.launch_pid, url: rec.url, message: "すでに動いています".into(), elapsed: 0.0 });
    }
    if tool.start_command.trim().is_empty() {
        return Ok(fail(began, "起動ファイルが設定されていません"));
    }
    let args: Vec<String> = tool.start_args.split_whitespace().map(str::to_string).collect();
    let work = if tool.work_dir.trim().is_empty() { Entries::find(tool).folder } else { PathBuf::from(tool.work_dir.trim()) };
    t.event(&Event { kind: "起動開始".into(), result: trace::INFO.into(), tool_name: tool.display_name.clone(), app_id: tool.app_id.clone(),
                     detail: tool.start_command.clone(), ..Default::default() });
    let mut child = match process::spawn_entry(&tool.start_command, &args, Some(&work), &tool_output_log(p, &tool.app_id), &[]) {
        Ok(c) => c,
        Err(e) => {
            t.event(&ev(tool, "起動失敗", trace::FAILED, &format!("起動ファイルを実行できなかった: {e}"), 0));
            return Ok(fail(began, &format!("起動ファイルを実行できませんでした: {e}")));
        }
    };
    let launch = Identity::of(child.id());
    let mut exited: Option<i32> = None;
    let only_process = by_process_only(tool);
    // 入口のあるツールは、入口の答えだけで決める (推測しない)
    let look_at_windows = !Entries::find(tool).has_check();
    let mut seen: Option<(Identity, Instant)> = None;
    loop {
        if exited.is_none() {
            if let Ok(Some(status)) = child.try_wait() {
                exited = Some(status.code().unwrap_or(-1));
            }
        }
        let now = check(tool, None);
        if now.state == State::Ready || (now.state == State::Starting && tool.ui_mode == "app") {
            let rec = record_for(tool, &now, launch.as_ref(), None);
            runstate::put(&p.running_state(), rec.clone())?;
            let elapsed = began.elapsed().as_secs_f64();
            t.event(&Event { kind: "起動".into(), result: trace::OK.into(), tool_name: tool.display_name.clone(), app_id: tool.app_id.clone(),
                             pid: rec.pid, port: tool.port, elapsed: Some(elapsed), ..Default::default() });
            return Ok(StartOutcome { ok: true, adopted: false, pid: rec.pid, launch_pid: rec.launch_pid, url: rec.url, message: "起動しました".into(), elapsed });
        }
        // 起動ファイルが 0 以外で終わり、ツールも答えない: 起動できなかった
        if let Some(code) = exited.filter(|c| *c != 0) {
            if !now.alive() {
                let msg = format!("起動ファイルが終了した (戻り値 {code})");
                t.event(&ev(tool, "起動失敗", trace::FAILED, &msg, 0));
                return Ok(fail(began, &msg));
            }
        }
        // 本体が自分の窓を出したら「起動した」。確かめる口の無いツールは、本体がしばらく生きていればよい
        if look_at_windows {
            let mut ids: Vec<Identity> = launch.iter().cloned().chain(launch.iter().flat_map(|l| process::own_descendants(l.pid, &Entries::find(tool).folder))).collect();
            ids.extend(own_processes(p, tool));
            ids.retain(|i| !process::is_shell(&i.exe) && i.still_same());
            ids.sort_by_key(|i| i.started);
            let window = with_window(&ids).filter(|_| cfg!(windows)).cloned();
            let (body, sure) = match (window, seen.take()) {
                (Some(w), _) => (Some(w), true),
                _ if !only_process => (None, false),
                (None, Some((i, at))) if i.still_same() => {
                    // EXE を直接起動したなら 2 秒。起動ファイルを挟むなら、窓が出るまでもう少し待つ
                    let wait = if cfg!(windows) && launch.as_ref() != Some(&i) { 10 } else { 2 };
                    let sure = at.elapsed() > Duration::from_secs(wait);
                    seen = Some((i.clone(), at));
                    (Some(i), sure)
                }
                _ => {
                    seen = ids.first().map(|i| (i.clone(), Instant::now()));
                    (None, false)
                }
            };
            if let (Some(body), true) = (body, sure) {
                let rec = record_for(tool, &Check { window: true, ..by_process(Some(body.pid)) }, launch.as_ref(), None);
                runstate::put(&p.running_state(), rec.clone())?;
                let elapsed = began.elapsed().as_secs_f64();
                t.event(&Event { kind: "起動".into(), result: trace::OK.into(), tool_name: tool.display_name.clone(), app_id: tool.app_id.clone(),
                                 pid: rec.pid, elapsed: Some(elapsed), ..Default::default() });
                return Ok(StartOutcome { ok: true, adopted: false, pid: rec.pid, launch_pid: rec.launch_pid, url: String::new(), message: "起動しました (窓とプロセスで確かめた)".into(), elapsed });
            }
        }
        if began.elapsed() >= timeout {
            // 起動できなかったプロセスを放置しない (起動したプロセスと子、起動ファイルが起こした本体だけ。確かめてから)
            if let Some(id) = &launch {
                for o in own_processes(p, tool).iter().filter(|o| o.started >= id.started) {
                    process::terminate_verified(o);
                }
                for d in process::own_descendants(id.pid, &Entries::find(tool).folder) {
                    process::terminate_verified(&d);
                }
                process::terminate_verified(id);
            }
            let msg = format!("起動を確認できませんでした ({} 秒)", timeout.as_secs());
            t.event(&ev(tool, "起動失敗", trace::FAILED, &msg, 0));
            return Ok(fail(began, &msg));
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn fail(began: Instant, message: &str) -> StartOutcome {
    StartOutcome { ok: false, adopted: false, pid: 0, launch_pid: 0, url: String::new(), message: message.into(), elapsed: began.elapsed().as_secs_f64() }
}

fn ev(tool: &Tool, kind: &str, result: &str, cause: &str, pid: u32) -> Event {
    Event { kind: kind.into(), result: result.into(), tool_name: tool.display_name.clone(), app_id: tool.app_id.clone(), cause: cause.into(), pid, port: tool.port, ..Default::default() }
}

fn record_for(tool: &Tool, c: &Check, launch: Option<&Identity>, old: Option<&Running>) -> Running {
    let mut r = old.cloned().unwrap_or_default();
    r.app_id = tool.app_id.clone();
    r.display_name = tool.display_name.clone();
    r.port = tool.port;
    r.health_url = health_url(tool);
    r.url = if !c.url.is_empty() { c.url.clone() } else if tool.port > 0 && !c.window { format!("http://127.0.0.1:{}/", tool.port) } else { String::new() };
    r.app_root = Entries::find(tool).folder.to_string_lossy().into_owned();
    r.start_command = tool.start_command.clone();
    r.work_dir = tool.work_dir.clone();
    r.stop_command = tool.stop_command.clone();
    r.stop_method = tool.stop_method.clone();
    r.ui_mode = if tool.ui_mode.is_empty() { "browser".into() } else { tool.ui_mode.clone() };
    r.confirmed = c.state == State::Ready;
    r.contract = "legacy".into();
    r.by_port = confirms_by_port(tool, &Entries::find(tool));
    if r.started_at == 0.0 {
        r.started_at = runstate::now_epoch();
    }
    if c.pid != 0 {
        r.pid = c.pid;
        if let Some(id) = Identity::of(c.pid) {
            r.pid_started = id.started;
            r.pid_exe = id.exe.to_string_lossy().into_owned();
        }
    }
    if let Some(id) = launch {
        r.launch_pid = id.pid;
        r.launch_started = id.started;
        r.launch_exe = id.exe.to_string_lossy().into_owned();
        if r.pid == 0 {
            r.pid = id.pid;
            r.pid_started = id.started;
            r.pid_exe = r.launch_exe.clone();
        }
    }
    r
}

#[derive(Debug, Clone, Default)]
pub struct StopOutcome {
    pub stopped: bool,
    /// 処理中で断られた (強制終了するかは利用者が決める)
    pub refused: bool,
    pub method: String,
    pub message: String,
}

/// 止める (順番は先頭のコメント)。`force` は利用者が強制終了を選んだとき
pub fn stop(p: &Placement, t: &Trace, tool: &Tool, force: bool) -> Result<StopOutcome> {
    let records = runstate::read_all(&p.running_state());
    let mut record = records.get(&tool.app_id).cloned();
    if !record_alive(record.as_ref()) && by_process_only(tool) {
        // 記録が無い・古い: フォルダーから起動した窓を、このツールとして止める
        let now = running(p, tool, None);
        if now.alive() {
            record = Some(record_for(tool, &now, None, None));
        }
    }
    let entries = Entries::find(tool);
    let mut out = StopOutcome::default();
    let force_args: Vec<String> = if force { vec!["--force".into()] } else { vec![] };

    if let Some(stop_entry) = &entries.stop {
        let (code, text) = run_entry(stop_entry, &entries.folder, &force_args, STOP_TIMEOUT, &[("STOP_NOPAUSE", "1")]);
        let first = first_line(&text);
        match code {
            Some(0) => {
                out.stopped = wait_stopped(tool, record.as_ref(), Duration::from_secs(30));
                out.method = STOP_FILE.into();
                out.message = if out.stopped { "正常に終了しました".into() } else { format!("{STOP_FILE} を実行しましたが、まだ動いています") };
            }
            other => {
                out.message = format!("{STOP_FILE} の終了コードが {}{}", other.map(|c| c.to_string()).unwrap_or("?".into()),
                                      if first.is_empty() { String::new() } else { format!(": {first}") });
                out.refused = true;
            }
        }
        if out.stopped || !force {
            return finish(p, t, tool, out, record.as_ref());
        }
    }

    let mut attempts: Vec<&str> = match tool.stop_method.as_str() {
        "" | "auto" => vec!["stop_bat", "shutdown_api", "pid"],
        "pid" => vec!["pid"],
        other => vec![other, "pid"],
    };
    if tool.ui_mode == "app" && matches!(tool.stop_method.as_str(), "" | "auto") {
        attempts.insert(0, "close_window");
    } else if matches!(tool.stop_method.as_str(), "" | "auto") && record.as_ref().is_some_and(|r| r.url.is_empty() && !process::is_shell(Path::new(&r.pid_exe)) && process::has_own_window(r.pid)) {
        // 自分の窓を出して動いている: まず × と同じように閉じる
        attempts.insert(attempts.len() - 1, "close_window");
    }
    if !check(tool, record.as_ref()).alive() && !record_alive(record.as_ref()) {
        out.stopped = true;
        out.method = "none".into();
        out.message = "動いていませんでした".into();
        return finish(p, t, tool, out, record.as_ref());
    }
    for attempt in attempts {
        match attempt {
            "stop_bat" => {
                let Some(bat) = stop_bat(tool) else { continue };
                let folder = bat.parent().map(Path::to_path_buf).unwrap_or_default();
                let (code, text) = run_entry(&bat, &folder, &force_args, Duration::from_secs(30), &[("STOP_NOPAUSE", "1")]);
                if code == Some(0) || wait_stopped(tool, record.as_ref(), Duration::from_secs(2)) {
                    if wait_stopped(tool, record.as_ref(), Duration::from_secs(30)) {
                        out = StopOutcome { stopped: true, refused: false, method: "stop.bat".into(), message: "正常に終了しました".into() };
                        break;
                    }
                    out.message = "stop.bat を実行しましたが、まだ応答しています".into();
                } else {
                    out.message = format!("stop.bat が止めませんでした: {}", first_lines(&text, 2));
                    out.refused = true;
                    if !force {
                        break;
                    }
                }
            }
            "shutdown_api" => {
                if tool.port <= 0 {
                    continue;
                }
                let url = format!("http://127.0.0.1:{}/api/shutdown", tool.port);
                let body = format!("{{\"force\": {force}}}");
                match http::post_json(&url, &body, &[], Duration::from_secs(5)) {
                    Ok(r) if r.status == 409 => {
                        let running: Vec<String> = serde_json::from_str::<Value>(&r.body).ok()
                            .and_then(|v| v.get("running").and_then(Value::as_array).cloned())
                            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                            .unwrap_or_default();
                        out.message = format!("実行中の処理があります: {}", if running.is_empty() { "(不明)".into() } else { running.join("、") });
                        out.refused = true;
                        if !force {
                            break;
                        }
                    }
                    Ok(r) if r.status == 200 => {
                        if wait_stopped(tool, record.as_ref(), Duration::from_secs(30)) {
                            out = StopOutcome { stopped: true, refused: false, method: "shutdown-api".into(), message: "正常に終了しました".into() };
                            break;
                        }
                    }
                    Ok(r) => out.message = format!("停止要求が断られました (HTTP {})", r.status),
                    Err(e) => out.message = format!("停止要求を送れませんでした: {e}"),
                }
            }
            "close_window" => {
                if let Some(r) = &record {
                    let mut asked = false;
                    for id in identities(r).iter().filter(|i| i.still_same()) {
                        for pid in std::iter::once(id.pid).chain(process::own_descendants(id.pid, &entries.folder).iter().map(|i| i.pid)) {
                            asked |= process::close_windows(pid);
                        }
                    }
                    if asked && wait_stopped(tool, record.as_ref(), Duration::from_secs(10)) {
                        out = StopOutcome { stopped: true, refused: false, method: "close_window".into(), message: "正常に終了しました".into() };
                        break;
                    }
                }
            }
            _ => {
                // PID: 記録と**同じプロセス**のときだけ (起動時刻・実行ファイルで確かめる)
                if let Some(r) = &record {
                    let mut ok = false;
                    for id in identities(r) {
                        for d in process::own_descendants(id.pid, &entries.folder) {
                            process::terminate_verified(&d);
                        }
                        ok |= process::terminate_verified(&id);
                    }
                    if ok && wait_stopped(tool, record.as_ref(), Duration::from_secs(10)) {
                        out = StopOutcome { stopped: true, refused: false, method: "pid".into(), message: "プロセスを終了しました".into() };
                        break;
                    }
                }
            }
        }
    }
    if !out.stopped && out.message.is_empty() {
        out.message = "止める方法がありませんでした".into();
    }
    finish(p, t, tool, out, record.as_ref())
}

fn finish(p: &Placement, t: &Trace, tool: &Tool, out: StopOutcome, _record: Option<&Running>) -> Result<StopOutcome> {
    if out.stopped {
        runstate::remove(&p.running_state(), &tool.app_id)?;
        t.event(&ev(tool, "停止", trace::OK, &out.method, 0));
    } else if out.refused {
        t.event(&ev(tool, "停止を見送り", trace::WARNING, &out.message, 0));
    } else {
        t.event(&ev(tool, "停止失敗", trace::FAILED, &out.message, 0));
    }
    Ok(out)
}

fn identities(r: &Running) -> Vec<Identity> {
    let mut v = Vec::new();
    if r.pid != 0 && r.pid_started != 0 {
        v.push(Identity { pid: r.pid, started: r.pid_started, exe: r.pid_exe.clone().into() });
    }
    if r.launch_pid != 0 && r.launch_started != 0 && r.launch_pid != r.pid {
        v.push(Identity { pid: r.launch_pid, started: r.launch_started, exe: r.launch_exe.clone().into() });
    }
    v
}

fn record_alive(r: Option<&Running>) -> bool {
    r.map(|r| identities(r).iter().any(Identity::still_same)).unwrap_or(false)
}

fn wait_stopped(tool: &Tool, record: Option<&Running>, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let c = check(tool, record);
        let gone = !c.alive() && c.state != State::Unknown && !record_alive(record);
        if gone {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn stop_bat(tool: &Tool) -> Option<PathBuf> {
    let configured = tool.stop_command.trim().trim_matches('"');
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        return p.is_file().then_some(p);
    }
    let start = tool.start_command.trim().trim_matches('"');
    let candidate = Path::new(start).parent()?.join("stop.bat");
    candidate.is_file().then_some(candidate)
}

fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").chars().take(120).collect()
}

fn first_lines(text: &str, n: usize) -> String {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).take(n).collect::<Vec<_>>().join(" / ").chars().take(160).collect()
}

#[derive(Debug, Clone)]
pub struct Adopted {
    pub app_id: String,
    pub check: Check,
}

/// 動いているツールを引き継ぐ (Python 版 `adopt_running`)。記録があっても、起動確認が答えなければ落とす
pub fn adopt(p: &Placement, tools: &[Tool]) -> Result<Vec<Adopted>> {
    let records = runstate::read_all(&p.running_state());
    // 全部のツールを同時に確かめる (Windows では、閉じたポートへの接続が断られるまで 2 秒ほどかかる。
    // 1つずつだと、ツールが多いと起動が数十秒止まる)
    let checks: Vec<(Tool, Check)> = std::thread::scope(|sc| {
        let handles: Vec<_> = tools.iter().map(|tool| {
            let rec = records.get(&tool.app_id).cloned();
            sc.spawn(move || (tool.clone(), running(p, tool, rec.as_ref())))
        }).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut keep = std::collections::BTreeMap::new();
    let mut adopted = Vec::new();
    for (tool, c) in checks {
        if c.alive() {
            keep.insert(tool.app_id.clone(), record_for(&tool, &c, None, records.get(&tool.app_id)));
            adopted.push(Adopted { app_id: tool.app_id.clone(), check: c });
        }
    }
    runstate::write_all(&p.running_state(), &keep)?;
    Ok(adopted)
}
