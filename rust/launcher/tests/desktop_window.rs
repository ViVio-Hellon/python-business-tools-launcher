//! デスクトップ版の起動確認 (連携契約 v1 §3): ready が届かないときは「そのツールの窓」で確かめる。
//! * 窓が出ない偽ツール → 起動待ちの時間で起動失敗。プロセスは落とさず番号を返す
//! * 遅れて窓が出る偽ツール → 窓が出たところで起動済み (ready 無し)
//! * 子プロセスが出した窓も数える。**よそのプロセスの窓は数えない**
//! 窓の無い OS でも動くよう、窓の代わりに「窓を出したプロセスの番号」を書いた印のファイルを見る探し方に差し替える。
//! Windows では、本物の窓 (tkinter) と本物の探し方 (`process::has_window_in_tree`) でも確かめる。
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use launcher::contract::{self, LaunchResult, Mode, Spec, WindowProbe};
use launcher::process::{self, Identity};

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

fn fake() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("compat").join("fake_desktop.py").to_string_lossy().into_owned()
}

/// 印のファイルに書かれた番号が、起動したプロセスかその子孫のときだけ「窓が出た」
fn marker_probe(marker: PathBuf) -> WindowProbe {
    Arc::new(move |root: u32| {
        let Ok(text) = std::fs::read_to_string(&marker) else { return false };
        let Ok(pid) = text.trim().parse::<u32>() else { return false };
        pid == root || process::descendants(root).contains(&pid)
    })
}

fn spec(py: &str, args: &[&str], probe: WindowProbe) -> Spec {
    let mut prefix = vec![fake()];
    prefix.extend(args.iter().map(|s| s.to_string()));
    Spec { app_id: "fake.desktop".into(), program: PathBuf::from(py), prefix, mode: Mode::Desktop, envs: vec![], window_probe: probe }
}

fn kill_tree(pid: u32) {
    for d in process::descendants(pid) {
        if let Some(i) = Identity::of(d) {
            process::terminate_verified(&i);
        }
    }
    if let Some(i) = Identity::of(pid) {
        process::terminate_verified(&i);
    }
}

#[test]
fn 窓が出ないツールは起動失敗にし_プロセスは落とさない() {
    let Some(py) = python() else { return };
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("window.txt");
    let s = spec(&py, &["--window", "never"], marker_probe(marker));
    let began = Instant::now();
    let (r, l) = contract::launch(&s, Duration::from_secs(4), None).unwrap();
    let LaunchResult::NoWindow { pid } = r else { panic!("{r:?}") };
    assert!(began.elapsed() >= Duration::from_secs(4), "起動待ちの時間より早く決めた");
    assert_eq!(pid, l.child.id());
    assert!(process::alive(pid), "動いているプロセスを勝手に落とした");
    // 利用者が「止める」を選んだとき
    contract::stop_launched(&l);
    let end = Instant::now() + Duration::from_secs(10);
    while process::alive(pid) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!process::alive(pid));
}

#[test]
fn 遅れて窓が出るツールは窓が出たところで起動済み() {
    let Some(py) = python() else { return };
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("window.txt");
    let m = marker.to_string_lossy().into_owned();
    let s = spec(&py, &["--window", "late", "--delay", "2", "--marker", &m], marker_probe(marker.clone()));
    let began = Instant::now();
    let (r, l) = contract::launch(&s, Duration::from_secs(20), None).unwrap();
    let took = began.elapsed();
    assert!(matches!(r, LaunchResult::Ready { confirmed: false, .. }), "{r:?}");
    assert!(took >= Duration::from_secs(2), "窓が出る前に起動済みにした ({took:?})");
    assert!(took < Duration::from_secs(10), "窓が出てからも待った ({took:?})");
    kill_tree(l.child.id());
}

#[test]
fn 子プロセスの窓も数える() {
    let Some(py) = python() else { return };
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("window.txt");
    let m = marker.to_string_lossy().into_owned();
    let s = spec(&py, &["--window", "late", "--delay", "1", "--child", "--marker", &m], marker_probe(marker.clone()));
    let (r, l) = contract::launch(&s, Duration::from_secs(20), None).unwrap();
    assert!(matches!(r, LaunchResult::Ready { confirmed: false, .. }), "{r:?}");
    let child: u32 = std::fs::read_to_string(&marker).unwrap().trim().parse().unwrap();
    assert_ne!(child, l.child.id(), "窓を出したのは子");
    kill_tree(l.child.id());
}

#[test]
fn よそのプロセスの窓は数えない() {
    let Some(py) = python() else { return };
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("window.txt");
    // 試験のプロセス自身 (起動したツールの子孫ではない) が「窓を出した」ことにする
    std::fs::write(&marker, std::process::id().to_string()).unwrap();
    let s = spec(&py, &["--window", "never"], marker_probe(marker));
    let (r, l) = contract::launch(&s, Duration::from_secs(3), None).unwrap();
    assert!(matches!(r, LaunchResult::NoWindow { .. }), "{r:?}");
    kill_tree(l.child.id());
}

#[cfg(windows)]
#[test]
fn windows_では本物の窓で確かめる() {
    let Some(py) = python() else { return };
    // 窓の出ないツール: 本物の探し方でも窓は無い
    let s = spec(&py, &["--window", "never"], contract::real_window_probe());
    let (r, l) = contract::launch(&s, Duration::from_secs(3), None).unwrap();
    assert!(matches!(r, LaunchResult::NoWindow { .. }), "{r:?}");
    kill_tree(l.child.id());
    // 子プロセスが遅れて本物の窓 (tkinter) を出す
    let s = spec(&py, &["--window", "late", "--delay", "2", "--child", "--tk"], contract::real_window_probe());
    let began = Instant::now();
    let (r, l) = contract::launch(&s, Duration::from_secs(30), None).unwrap();
    assert!(matches!(r, LaunchResult::Ready { confirmed: false, .. }), "{r:?}");
    assert!(began.elapsed() >= Duration::from_secs(2));
    kill_tree(l.child.id());
}
