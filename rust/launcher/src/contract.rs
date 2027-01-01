//! C3: 連携契約 v1 (`docs/連携契約_v1.md`) のツールの起動・通知・状態確認・停止・引き継ぎ。
//!
//! * EXE を**直接**起動する (`--launcher-protocol 1`、ブラウザー版は `--browser` も)。bat や vbs を挟まない (§2)
//! * 標準出力は JSON Lines の通知だけ。`progress` を読み飛ばし、`ready` か `error` を待つ。
//!   **ready のあとも標準出力と標準エラーを読み続ける** (溜まるとツールが固まる。§3)
//! * デスクトップ版も ready を出す (url は付けない。§3)。ready が届けばすぐ起動済み。届かないときは、
//!   **そのツールの窓が出たこと**を確かめてから起動済みとする。窓は、起動したプロセスとその子孫のものだけを見る。
//!   起動待ちの時間内に ready も窓も無ければ起動失敗 (`NoWindow`)。動いているプロセスは落とさず、
//!   止めるかは利用者に聞く
//! * ブラウザー版の URL は、開く前に確かめる: http・ホストは 127.0.0.1 だけ・`GET /api/health` の
//!   app_id と pid が通知と一致・ready が true。プロキシは通さない (§4)
//! * `--status`: 1 行の JSON。0 = 使える (ready・busy)、2 = 準備中、1 = 動いていない (§5)
//! * `--stop`: 0 = 止めた、3 = 処理中なので止めなかった、1 = 失敗。1 行目が理由の文 (§6)。
//!   **画面を閉じるのは 0 のときだけ** (呼び出し側が、この結果を見て閉じる)
//! * 起動したツールは、ランチャーが終わっても動き続ける (Job Object に入れない。§7)
//! * 契約に対応していないツールには `--launcher-protocol` を渡さない (このモジュールを使わない)

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::http;
use crate::process::{self, Identity};

pub const PROTOCOL: i64 = 1;
pub const STATUS_TIMEOUT: Duration = Duration::from_secs(10);
pub const STOP_TIMEOUT: Duration = Duration::from_secs(60);
/// 窓だけのツール (連携契約 v1 §1 の「使うモード」)
pub const DESKTOP_ONLY: [&str; 2] = ["photo-cleaner", "nlm.ainput-collect"];

pub fn desktop_only(app_id: &str) -> bool {
    DESKTOP_ONLY.contains(&app_id)
}

/// 窓を探す間隔 (ready を待つ合間に見る)
pub const WINDOW_POLL: Duration = Duration::from_millis(500);

/// 「そのツールの窓が出たか」を見る関数。引数は起動したプロセスの番号。
/// 本番は `process::has_window_in_tree` (その番号と子孫の見えている窓)。試験では差し替える
pub type WindowProbe = std::sync::Arc<dyn Fn(u32) -> bool + Send + Sync>;

pub fn real_window_probe() -> WindowProbe {
    std::sync::Arc::new(process::has_window_in_tree)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Desktop,
    Browser,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Desktop => "desktop",
            Mode::Browser => "browser",
        }
    }
    pub fn parse(text: &str) -> Self {
        if text.trim() == "browser" { Mode::Browser } else { Mode::Desktop }
    }
}

/// どう起動するか。本番では `program` がツールの EXE、`prefix` は空 (試験では python と偽ツールの道)
#[derive(Clone)]
pub struct Spec {
    pub app_id: String,
    pub program: PathBuf,
    pub prefix: Vec<String>,
    pub mode: Mode,
    pub envs: Vec<(String, String)>,
    /// デスクトップ版で ready が届かないときに、窓が出たかを見る
    pub window_probe: WindowProbe,
}

impl std::fmt::Debug for Spec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spec").field("app_id", &self.app_id).field("program", &self.program)
            .field("prefix", &self.prefix).field("mode", &self.mode).finish()
    }
}

impl Spec {
    /// 設定の1行から作る (desktop_path / browser_path が別ならそちら。無ければ start_command)
    pub fn from_tool(tool: &crate::settings::Tool) -> Self {
        let mode = Mode::parse(&tool.launch_mode);
        let path = match mode {
            Mode::Desktop if !tool.desktop_path.trim().is_empty() => tool.desktop_path.trim(),
            Mode::Browser if !tool.browser_path.trim().is_empty() => tool.browser_path.trim(),
            _ => tool.start_command.trim(),
        };
        let app_id = if tool.contract_app_id.trim().is_empty() { &tool.app_id } else { &tool.contract_app_id };
        Self { app_id: app_id.trim().to_string(), program: PathBuf::from(path.trim_matches('"')), prefix: vec![], mode, envs: vec![],
               window_probe: real_window_probe() }
    }

    /// 管理下で起動するときの引数 (§2)
    pub fn launch_args(&self) -> Vec<String> {
        let mut a = self.prefix.clone();
        if self.mode == Mode::Browser {
            a.push("--browser".into());
        }
        a.push("--launcher-protocol".into());
        a.push("1".into());
        a
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.prefix).args(args).stdin(Stdio::null());
        for (k, v) in &self.envs {
            cmd.env(k, v);
        }
        cmd
    }
}

/// 起動通知 (ready / error / progress)
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub event: String,
    pub app_id: String,
    pub mode: String,
    pub pid: u32,
    pub version: String,
    pub url: String,
    pub reused: bool,
    pub code: String,
    pub message: String,
}

/// 1 行を通知として読む。契約の形でなければ理由を返す
pub fn parse_notice(line: &str) -> Result<Notice, String> {
    let line = line.trim_start_matches('\u{feff}');
    let v: Value = serde_json::from_str(line).map_err(|_| format!("JSON ではない行: {}", crate::trace::redact(line)))?;
    let m = v.as_object().ok_or("JSON の { } ではない")?;
    if m.get("protocol").and_then(Value::as_i64) != Some(PROTOCOL) {
        return Err("protocol が数値の 1 ではない".into());
    }
    let s = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    Ok(Notice {
        event: s("event"),
        app_id: s("app_id"),
        mode: s("mode"),
        pid: m.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32,
        version: s("version"),
        url: s("url"),
        reused: m.get("reused").and_then(Value::as_bool).unwrap_or(false),
        code: s("code"),
        message: s("message"),
    })
}

/// ready の形を確かめる (§3)
pub fn check_ready(n: &Notice, spec: &Spec) -> Result<(), String> {
    let mut problems = Vec::new();
    if n.app_id != spec.app_id {
        problems.push(format!("app_id が {} ではない ({})", spec.app_id, n.app_id));
    }
    if n.mode != spec.mode.as_str() {
        problems.push(format!("mode が {} ではない ({})", spec.mode.as_str(), n.mode));
    }
    if n.pid == 0 {
        problems.push("pid が無い".into());
    }
    if n.version.is_empty() {
        problems.push("version が無い".into());
    }
    if spec.mode == Mode::Browser && n.url.is_empty() {
        problems.push("ブラウザー版なのに url が無い".into());
    }
    if spec.mode == Mode::Desktop && !n.url.is_empty() {
        problems.push("デスクトップ版なのに url がある".into());
    }
    if problems.is_empty() { Ok(()) } else { Err(problems.join(" / ")) }
}

/// 開く前に URL を確かめる (§4): http・127.0.0.1・health の app_id と pid が通知と一致・ready が true
pub fn verify_url(url: &str, app_id: &str, pid: u32) -> Result<(), String> {
    let u = http::parse_local(url).ok_or_else(|| format!("この端末 (127.0.0.1) の http の URL ではない: {}", crate::trace::redact(url)))?;
    if u.host != "127.0.0.1" {
        return Err(format!("ホストが 127.0.0.1 ではない ({})", u.host));
    }
    let health = format!("http://127.0.0.1:{}/api/health", u.port);
    let r = http::get(&health, Duration::from_secs(5)).map_err(|e| format!("/api/health を読めない: {e}"))?;
    let v: Value = serde_json::from_str(&r.body).map_err(|_| "/api/health が JSON ではない".to_string())?;
    if v.get("app_id").and_then(Value::as_str) != Some(app_id) {
        return Err("health の app_id が通知と合わない".into());
    }
    if v.get("pid").and_then(Value::as_u64) != Some(pid as u64) {
        return Err("health の pid が通知と合わない".into());
    }
    if v.get("ready").and_then(Value::as_bool) != Some(true) {
        return Err("health の ready が true ではない".into());
    }
    Ok(())
}

/// 起動したツール。標準出力・標準エラーは裏で読み続ける (`Drop` しても子は止めない)
pub struct Launched {
    pub child: Child,
    pub identity: Option<Identity>,
    rx: Receiver<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LaunchResult {
    /// 使える。`url` はブラウザー版だけ (確かめ済み)。`confirmed` が偽なら ready 無しで、プロセスで確かめた
    Ready { pid: u32, url: String, version: String, reused: bool, confirmed: bool },
    /// ツールが error を出した
    Error { code: String, message: String },
    /// ready の前に終わった (終了コード)
    Exited(Option<i32>),
    /// 時間切れ (ブラウザー版)。起動したプロセスは止めた
    Timeout,
    /// デスクトップ版で、起動待ちの時間内に ready も窓も無かった。プロセスは**動いたまま** (`pid`)。
    /// 止めるかは利用者に聞く (`stop_launched`)
    NoWindow { pid: u32 },
    /// 契約の形に合わない (理由)
    Invalid(String),
}

/// 起動を待つ時間。`progress` が届いたら、そこから `extend` 待つ (ただし起動から `max` まで)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Waits {
    pub base: Duration,
    pub extend: Duration,
    pub max: Duration,
}

/// 準備に時間のかかるツール (Coil-tools は最大 150 秒) のため、progress が届くたびに 90 秒延ばす。全体は 300 秒まで
pub const WAITS: Waits = Waits { base: Duration::from_secs(90), extend: Duration::from_secs(90), max: Duration::from_secs(300) };

/// progress が届いたときの、新しい待つ上限 (起動からの時間): 届いたときから extend。ただし max まで、縮めない
pub fn next_limit(elapsed: Duration, current: Duration, waits: Waits) -> Duration {
    if waits.extend.is_zero() {
        return current;
    }
    (elapsed + waits.extend).max(current).min(waits.max.max(current))
}

/// 待っている間の知らせ (起動中の窓に出す): progress の message と、いまの待つ上限 (起動からの秒)
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub message: String,
    pub limit: Duration,
}

/// 起動して、ready / error を待つ (progress では延ばさない。試験と互換のため)
pub fn launch(spec: &Spec, timeout: Duration, stderr_log: Option<&Path>) -> std::io::Result<(LaunchResult, Launched)> {
    launch_with(spec, Waits { base: timeout, extend: Duration::ZERO, max: timeout }, stderr_log, &mut |_| {})
}

/// 起動して、ready / error を待つ。progress が届くたびに `on_progress` を呼び、待つ上限を延ばす
pub fn launch_with(spec: &Spec, waits: Waits, stderr_log: Option<&Path>, on_progress: &mut dyn FnMut(&Waiting)) -> std::io::Result<(LaunchResult, Launched)> {
    let args = spec.launch_args();
    let mut cmd = Command::new(&spec.program);
    cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in &spec.envs {
        cmd.env(k, v);
    }
    process::detach(&mut cmd);
    let mut child = cmd.spawn()?;
    let identity = Identity::of(child.id());
    let stdout = child.stdout.take().expect("stdout");
    let stderr = child.stderr.take().expect("stderr");
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            let Ok(line) = line else { break };
            // 受け取り手がいなくなっても読み続ける (読み捨て)
            let _ = tx.send(line);
        }
    });
    let log_path = stderr_log.map(Path::to_path_buf);
    std::thread::spawn(move || drain(stderr, log_path));
    let mut launched = Launched { child, identity, rx };
    let result = wait_ready(spec, &mut launched, waits, on_progress);
    if result == LaunchResult::Timeout {
        stop_launched(&launched);
    }
    Ok((result, launched))
}

fn drain(mut r: impl Read, log: Option<PathBuf>) {
    let mut file = log.and_then(|p| {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        std::fs::OpenOptions::new().create(true).append(true).open(p).ok()
    });
    let mut buf = [0u8; 8192];
    loop {
        match r.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if let Some(f) = file.as_mut() {
                    use std::io::Write;
                    let _ = f.write_all(&buf[..n]);
                }
            }
        }
    }
}

fn wait_ready(spec: &Spec, l: &mut Launched, waits: Waits, on_progress: &mut dyn FnMut(&Waiting)) -> LaunchResult {
    let began = Instant::now();
    // 待つ上限 (起動からの時間)。progress が届くたびに、そこから extend 延ばす (max まで)
    let mut timeout = waits.base.min(waits.max.max(waits.base));
    let root = l.child.id();
    let mut stdout_closed = false;
    let mut next_window_look = Instant::now();
    loop {
        let left = timeout.saturating_sub(began.elapsed());
        if left.is_zero() {
            return match spec.mode {
                Mode::Browser => LaunchResult::Timeout,
                // デスクトップ版: 動いていれば落とさない (利用者に聞く)。終わっていれば終了として返す
                Mode::Desktop => match l.child.try_wait() {
                    Ok(Some(st)) => LaunchResult::Exited(st.code()),
                    _ => LaunchResult::NoWindow { pid: root },
                },
            };
        }
        let step = left.min(Duration::from_millis(200));
        let received = if stdout_closed {
            std::thread::sleep(step);
            Err(RecvTimeoutError::Timeout)
        } else {
            l.rx.recv_timeout(step)
        };
        match received {
            Ok(line) => {
                if line.trim().is_empty() {
                    continue;
                }
                let notice = match parse_notice(&line) {
                    Ok(n) => n,
                    Err(e) => return LaunchResult::Invalid(e),
                };
                match notice.event.as_str() {
                    "progress" => {
                        timeout = next_limit(began.elapsed(), timeout, waits);
                        on_progress(&Waiting { message: notice.message.clone(), limit: timeout });
                        continue;
                    }
                    "error" => return LaunchResult::Error { code: notice.code, message: notice.message },
                    "ready" => {
                        if let Err(e) = check_ready(&notice, spec) {
                            return LaunchResult::Invalid(e);
                        }
                        if spec.mode == Mode::Browser {
                            if let Err(e) = verify_url(&notice.url, &spec.app_id, notice.pid) {
                                return LaunchResult::Invalid(e);
                            }
                        }
                        return LaunchResult::Ready { pid: notice.pid, url: notice.url, version: notice.version, reused: notice.reused, confirmed: true };
                    }
                    other => return LaunchResult::Invalid(format!("知らない event: {other}")),
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            // 標準出力が閉じた。終わったとは限らない (デスクトップ版が窓だけで動くこともある)。待ち続ける
            Err(RecvTimeoutError::Disconnected) => stdout_closed = true,
        }
        if let Ok(Some(status)) = l.child.try_wait() {
            // 通知を読み切ってから終了を返す
            while let Ok(line) = l.rx.recv_timeout(Duration::from_millis(100)) {
                if let Ok(n) = parse_notice(&line) {
                    if n.event == "error" {
                        return LaunchResult::Error { code: n.code, message: n.message };
                    }
                    if n.event == "ready" && check_ready(&n, spec).is_ok() {
                        return LaunchResult::Ready { pid: n.pid, url: n.url, version: n.version, reused: n.reused, confirmed: true };
                    }
                }
            }
            return LaunchResult::Exited(status.code());
        }
        // デスクトップ版で ready がまだ: そのツール (起動したプロセスと子孫) の窓が出たか
        if spec.mode == Mode::Desktop && Instant::now() >= next_window_look {
            next_window_look = Instant::now() + WINDOW_POLL;
            if (spec.window_probe)(root) {
                return LaunchResult::Ready { pid: root, url: String::new(), version: String::new(), reused: false, confirmed: false };
            }
        }
    }
}

/// 起動したプロセスとその子だけを止める (確かめてから)。時間切れ・起動に失敗したとき
pub fn stop_launched(l: &Launched) {
    if let Some(id) = &l.identity {
        for d in process::descendants(id.pid) {
            if let Some(i) = Identity::of(d) {
                process::terminate_verified(&i);
            }
        }
        process::terminate_verified(id);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub app_id: String,
    pub code: Option<i32>,
    pub state: String,
    pub mode: String,
    pub pid: u32,
    pub url: String,
    pub message: String,
}

impl Status {
    /// 使える (ready・busy)
    pub fn usable(&self) -> bool {
        self.code == Some(0)
    }
}

/// `--status` (§5)
pub fn status(spec: &Spec) -> Status {
    status_within(spec, STATUS_TIMEOUT)
}

pub fn status_within(spec: &Spec, timeout: Duration) -> Status {
    let (code, out) = run_once(spec, &["--status"], timeout);
    let line = out.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let v: Value = serde_json::from_str(line).unwrap_or(Value::Null);
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    Status { app_id: s("app_id"), code, state: s("state"), mode: s("mode"), pid: v.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32, url: s("url"), message: s("message") }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopKind {
    /// 0: 止めた・もともと動いていない
    Stopped,
    /// 3: 処理中か未保存なので止めなかった (画面を残し、強制終了するか聞く)
    Refused,
    /// 1 (ほか): 失敗
    Failed,
}

#[derive(Debug, Clone)]
pub struct StopResult {
    pub kind: StopKind,
    pub code: Option<i32>,
    /// 1 行目の理由の文
    pub reason: String,
}

/// `--stop` (§6)。呼び出し側は `Stopped` のときだけ画面を閉じる
pub fn stop(spec: &Spec, force: bool) -> StopResult {
    let args: &[&str] = if force { &["--stop", "--force"] } else { &["--stop"] };
    let (code, out) = run_once(spec, args, STOP_TIMEOUT);
    let reason = out.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    let kind = match code {
        Some(0) => StopKind::Stopped,
        Some(3) => StopKind::Refused,
        _ => StopKind::Failed,
    };
    StopResult { kind, code, reason }
}

fn run_once(spec: &Spec, args: &[&str], timeout: Duration) -> (Option<i32>, String) {
    let mut cmd = spec.command(args);
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());
    process::detach(&mut cmd);
    let Ok(mut child) = cmd.spawn() else { return (None, String::new()) };
    let mut out = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = out.read_to_end(&mut s);
        String::from_utf8_lossy(&s).into_owned()
    });
    let deadline = Instant::now() + timeout;
    let code = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    (code, reader.join().unwrap_or_default())
}

/// 再起動したランチャーの引き継ぎ (§7): `--status` で聞き、使えるなら PID を確かめて引き継ぐ。
/// ブラウザー版は URL もあらためて確かめる。前回の URL や PID をそのまま使わない
pub fn adopt(spec: &Spec) -> Option<Status> {
    let s = status(spec);
    if !s.usable() || s.pid == 0 || !process::alive(s.pid) {
        return None;
    }
    if spec.mode == Mode::Browser || !s.url.is_empty() {
        verify_url(&s.url, &spec.app_id, s.pid).ok()?;
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(mode: Mode) -> Spec {
        Spec { app_id: "nlm.db-viewer".into(), program: "x.exe".into(), prefix: vec![], mode, envs: vec![],
               window_probe: std::sync::Arc::new(|_| false) }
    }

    #[test]
    fn progress_で待つ上限を延ばす() {
        let s = Duration::from_secs;
        // 150 秒かかるツール: 10 秒ごとに progress → 上限はいつも 150 秒より先にある
        let mut limit = WAITS.base;
        for t in (10..=150).step_by(10) {
            assert!(s(t) < limit, "{t} 秒で時間切れになる");
            limit = next_limit(s(t), limit, WAITS);
        }
        assert_eq!(limit, s(240));
        // 途中で progress が止まる: 最後の progress から 90 秒
        assert_eq!(next_limit(s(30), WAITS.base, WAITS), s(120));
        // 上限を超えない
        assert_eq!(next_limit(s(280), s(290), WAITS), s(300));
        // progress が無ければ 90 秒
        assert_eq!(WAITS.base, s(90));
    }

    #[test]
    fn 管理下の引数() {
        assert_eq!(spec(Mode::Desktop).launch_args(), vec!["--launcher-protocol", "1"]);
        assert_eq!(spec(Mode::Browser).launch_args(), vec!["--browser", "--launcher-protocol", "1"]);
    }

    #[test]
    fn ready_の形を確かめる() {
        let ok = parse_notice(r#"{"protocol":1,"event":"ready","app_id":"nlm.db-viewer","mode":"browser","pid":5,"version":"1.0.0","url":"http://127.0.0.1:5432/","reused":false}"#).unwrap();
        assert!(check_ready(&ok, &spec(Mode::Browser)).is_ok());
        assert!(check_ready(&ok, &spec(Mode::Desktop)).is_err(), "モードが違う");
        assert!(parse_notice(r#"{"protocol":"1","event":"ready"}"#).is_err(), "protocol は数値");
        assert!(parse_notice("起動しました").is_err(), "JSON ではない行");
        let other = parse_notice(r#"{"protocol":1,"event":"ready","app_id":"x","mode":"browser","pid":5,"version":"1","url":"http://127.0.0.1:1/"}"#).unwrap();
        assert!(check_ready(&other, &spec(Mode::Browser)).unwrap_err().contains("app_id"));
    }

    #[test]
    fn この端末でない_url_は開かない() {
        assert!(verify_url("http://192.168.0.2:8000/", "a", 1).is_err());
        assert!(verify_url("https://127.0.0.1:8000/", "a", 1).is_err());
        assert!(verify_url("http://localhost:8000/", "a", 1).unwrap_err().contains("127.0.0.1"));
    }
}
