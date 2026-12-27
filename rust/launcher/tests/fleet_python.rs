//! C6: 更新のため全 PC で止める印を、Python 版と Rust 版で読み書きし合う (一時フォルダーのマスタだけ)。
//! * Python 版が付けた印を Rust 版が読み、Rust 版が付けた印を Python 版が読む
//! * 返事・強制終了の依頼を相手が読める
//! * 起動ファイルの道が同じ印も外す (1.8.15)。アプリIDが変わったあとでも
//! * 待ち番 (launcher-waiter) は、ランチャーの印が外れたら起動して終わる
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use launcher::fleet;
use serde_json::Value;

const LOGIN: &str = "line01";
const PC: &str = "PC-TEST-01";

fn python() -> Option<String> {
    let p = std::env::var("BTL_PYTHON").ok().or_else(|| {
        ["python3", "python"].iter()
            .find(|n| Command::new(n).arg("--version").output().map(|o| o.status.success()).unwrap_or(false))
            .map(|s| s.to_string())
    });
    if p.is_none() {
        assert!(std::env::var("CI").is_err(), "CI では Python が要る");
    }
    p
}

struct Side {
    py: String,
    dir: tempfile::TempDir,
    master: PathBuf,
}

impl Side {
    fn new() -> Option<Self> {
        // この試験のプロセスの「この PC」を決める (Rust 側の this_pc)
        std::env::set_var("USERNAME", LOGIN);
        std::env::set_var("COMPUTERNAME", PC);
        let py = python()?;
        let dir = tempfile::tempdir().unwrap();
        let master = dir.path().join("share").join("launcher_ツール管理マスタ.sqlite3");
        let s = Self { py, dir, master };
        s.py_run(&["create"]);
        Some(s)
    }
    fn py_run(&self, args: &[&str]) -> String {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("compat").join("fleet_side.py");
        let out = Command::new(&self.py).arg(script)
            .arg(self.dir.path().join("local")).arg(self.dir.path().join("home")).arg(&self.master).args(args)
            .env("USERNAME", LOGIN).env("COMPUTERNAME", PC).env("PYTHONIOENCODING", "utf-8")
            .output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
    fn py_json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.py_run(args)).unwrap()
    }
}

#[test]
fn 印と返事と依頼を読み合う() {
    let Some(s) = Side::new() else { return };
    // Python が付けた印を Rust が読む
    s.py_run(&["begin", "nlm.all-tools", "日報複合ツール", r"\\srv\tools\日報\start.bat"]);
    let marks = fleet::under_maintenance(&s.master).unwrap();
    let m = &marks["nlm.all-tools"];
    assert_eq!((m.name.as_str(), m.started_by.as_str()), ("日報複合ツール", "line01 / PC-TEST-01"));
    assert_eq!(m.started_at.len(), 26, "マイクロ秒まで: {}", m.started_at);
    // Rust が付けた印 (ランチャーの印も) を Python が読む
    fleet::begin(&s.master, fleet::LAUNCHER_MARK, "ランチャー", "", "").unwrap();
    let py = s.py_json(&["marks"]);
    assert!(py[fleet::LAUNCHER_MARK].is_object() && py["nlm.all-tools"].is_object(), "{py}");
    assert_eq!(fleet::launcher_marked(&s.master), Some(true));

    // 返事: Rust が書き、Python が読む / その逆
    fleet::report(&s.master, "nlm.all-tools", fleet::BUSY, "集計を実行中").unwrap();
    let r = s.py_json(&["reports", "nlm.all-tools"]);
    assert_eq!((r[0]["state"].as_str(), r[0]["message"].as_str(), r[0]["pc_name"].as_str()), (Some("busy"), Some("集計を実行中"), Some(PC)));
    s.py_run(&["report", "nlm.all-tools", "stopped", "止めた"]);
    assert_eq!(fleet::my_report(&s.master, "nlm.all-tools").unwrap().unwrap().state, "stopped");

    // 強制終了の依頼: Python (管理者) が頼み、Rust (その PC) が受け取る。1回だけ
    s.py_run(&["force", "nlm.all-tools", LOGIN, PC]);
    assert!(fleet::take_force_request(&s.master, "nlm.all-tools").unwrap());
    assert!(!fleet::take_force_request(&s.master, "nlm.all-tools").unwrap());
    fleet::request_force(&s.master, "nlm.all-tools", LOGIN, PC).unwrap();
    assert_eq!(s.py_run(&["take", "nlm.all-tools"]), "true");

    // ランチャーの印を Python が外す → Rust の待ち番の見方でも外れた
    assert_eq!(s.py_run(&["end", fleet::LAUNCHER_MARK, ""]), "1");
    assert_eq!(fleet::launcher_marked(&s.master), Some(false));
}

#[test]
fn 起動ファイルの道が同じ印も外す() {
    let Some(s) = Side::new() else { return };
    // 上書きでアプリIDが変わった: 古いIDの印と新しいIDの印が、同じ起動ファイル (書き方違い) を指す
    s.py_run(&["begin", "old.id", "日報", r"\\srv\tools\日報\start.bat"]);
    fleet::begin(&s.master, "new.id", "日報", "", r"\\SRV\tools\日報\Start.bat\").unwrap();
    fleet::begin(&s.master, "other", "別のツール", "", r"\\srv\tools\別\start.bat").unwrap();
    let n = fleet::end(&s.master, "new.id", r"\\srv\tools\日報\start.bat").unwrap();
    assert_eq!(n, 2);
    let left = s.py_json(&["marks"]);
    assert!(left.get("old.id").is_none() && left.get("new.id").is_none(), "{left}");
    assert!(left["other"].is_object(), "別のツールの印は残す");
    // Python 版で外しても同じ
    s.py_run(&["begin", "a", "x", r"C:\t\x.bat;D:\y.bat"]);
    fleet::begin(&s.master, "b", "x", "", r"d:/Y.bat").unwrap();
    assert_eq!(s.py_run(&["end", "a", r"C:\t\x.bat"]), "1", "道が重ならなければ外さない (b は D:\\y.bat だけ)");
    assert_eq!(fleet::under_maintenance(&s.master).unwrap().len(), 2);
}

#[test]
fn 表の無い前の版のマスタでは印なし() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.sqlite3");
    rusqlite::Connection::open(&path).unwrap().execute_batch("CREATE TABLE tools(tool_no INTEGER)").unwrap();
    assert!(fleet::under_maintenance(&path).unwrap().is_empty());
    assert_eq!(fleet::launcher_marked(&path), Some(false));
    assert_eq!(fleet::launcher_marked(&dir.path().join("none.sqlite3")), None, "届かないときは「分からない」");
}

#[test]
fn 待ち番は印が外れたら起動して終わる() {
    let Some(s) = Side::new() else { return };
    fleet::begin(&s.master, fleet::LAUNCHER_MARK, "ランチャー", "", "").unwrap();
    let flag = s.dir.path().join("launched.txt");
    let pid_file = s.dir.path().join("waiter.pid");
    let command = serde_json::to_string(&vec![s.py.clone(), "-c".into(),
        format!("open(r'{}', 'w').write('ok')", flag.display())]).unwrap();
    let mut waiter = Command::new(env!("CARGO_BIN_EXE_launcher-waiter"))
        .args(["--master", &s.master.to_string_lossy(), "--command", &command, "--every", "0.2", "--pid-file", &pid_file.to_string_lossy()])
        .spawn().unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert!(waiter.try_wait().unwrap().is_none(), "印があるうちに終わった");
    assert!(!flag.exists(), "印があるうちに起動した");
    assert!(pid_file.exists(), "自分の番号を書く");
    s.py_run(&["end", fleet::LAUNCHER_MARK, ""]);
    let end = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(st) = waiter.try_wait().unwrap() { break st; }
        assert!(Instant::now() < end, "印が外れても終わらない");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(status.code(), Some(0));
    assert!((0..100).any(|_| { std::thread::sleep(Duration::from_millis(100)); flag.exists() }), "起動しなかった");
    assert!(!pid_file.exists(), "終わるとき番号のファイルを消す");
}

#[test]
fn 待ち番は時間を過ぎたら起動せずに終わる() {
    let Some(s) = Side::new() else { return };
    fleet::begin(&s.master, fleet::LAUNCHER_MARK, "ランチャー", "", "").unwrap();
    let flag = s.dir.path().join("launched.txt");
    let command = serde_json::to_string(&vec![s.py.clone(), "-c".into(), format!("open(r'{}', 'w')", flag.display())]).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_launcher-waiter"))
        .args(["--master", &s.master.to_string_lossy(), "--command", &command, "--every", "0.1", "--hours", "0.0003"])
        .status().unwrap();
    assert_eq!(st.code(), Some(1));
    assert!(!flag.exists());
}
