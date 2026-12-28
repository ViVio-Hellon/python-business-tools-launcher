//! 契約 v1 の起動待ち: progress が届くたびに、そこから待つ時間を延ばす (全体の上限まで)。
//! 本番は 90 秒・延ばす 90 秒・上限 300 秒 (contract::WAITS。計算は単体の試験で確かめる)。ここでは時間を縮めて
//! (2 秒・2 秒・6 秒)、偽ツール (rust/compat/fake_progress.py) で3つの場面を確かめる:
//! * 準備に時間がかかり、progress を出し続ける (最初の待ち時間より長くかかっても起動できる。本番の「150 秒」にあたる)
//! * 途中で progress が止まる (最後の progress から延ばした時間で時間切れ)
//! * progress を出し続けても、全体の上限で時間切れ
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use launcher::contract::{self, LaunchResult, Mode, Spec, Waits, Waiting};
use launcher::process::{self, Identity};

fn python() -> Option<String> {
    let p = std::env::var("BTL_PYTHON").ok().or_else(|| {
        ["python3", "python"].iter().find(|n| Command::new(n).arg("--version").output().map(|o| o.status.success()).unwrap_or(false)).map(|s| s.to_string())
    });
    if p.is_none() { assert!(std::env::var("CI").is_err(), "CI では Python が要る"); }
    p
}

fn spec(py: &str, kind: &str) -> Spec {
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("compat").join("fake_progress.py");
    Spec {
        app_id: "fake.progress".into(), program: PathBuf::from(py),
        prefix: vec![fake.to_string_lossy().into_owned(), "--kind".into(), kind.into(), "--app-id".into(), "fake.progress".into()],
        mode: Mode::Desktop, envs: vec![("PYTHONIOENCODING".into(), "utf-8".into())],
        window_probe: Arc::new(|_| false),
    }
}

const W: Waits = Waits { base: Duration::from_secs(2), extend: Duration::from_secs(2), max: Duration::from_secs(6) };

fn run(kind: &str) -> Option<(LaunchResult, Duration, Vec<Waiting>, u32)> {
    let py = python()?;
    let mut seen = Vec::new();
    let began = Instant::now();
    let (r, l) = contract::launch_with(&spec(&py, kind), W, None, &mut |w| seen.push(w.clone())).unwrap();
    let took = began.elapsed();
    Some((r, took, seen, l.child.id()))
}

fn kill(pid: u32) {
    if let Some(i) = Identity::of(pid) { process::terminate_verified(&i); }
}

#[test]
fn 時間がかかっても_progress_を出し続ければ起動できる() {
    let Some((r, took, seen, pid)) = run("long") else { return };
    assert!(matches!(r, LaunchResult::Ready { confirmed: true, .. }), "{r:?}");
    assert!(took >= Duration::from_secs(4), "最初の待ち時間 (2 秒) より長くかかった起動: {took:?}");
    assert!(seen.len() >= 6, "progress を知らせる: {}", seen.len());
    assert!(seen.iter().all(|w| w.message.starts_with("データを読み込んでいます")), "message を渡す");
    assert!(seen.last().unwrap().limit > W.base, "待つ上限を延ばす");
    kill(pid);
}

#[test]
fn 途中で_progress_が止まれば_そこから延ばした時間で時間切れ() {
    let Some((r, took, seen, pid)) = run("stall") else { return };
    assert!(matches!(r, LaunchResult::NoWindow { .. }), "デスクトップ版: 動いたまま時間切れ {r:?}");
    assert_eq!(seen.len(), 2);
    assert!(took >= Duration::from_millis(2400) && took < Duration::from_secs(5), "最後の progress (約 0.5 秒) から 2 秒: {took:?}");
    kill(pid);
}

#[test]
fn progress_を出し続けても全体の上限で時間切れ() {
    let Some((r, took, _seen, pid)) = run("forever") else { return };
    assert!(matches!(r, LaunchResult::NoWindow { .. }), "{r:?}");
    assert!(took >= Duration::from_secs(6) && took < Duration::from_secs(8), "上限 6 秒: {took:?}");
    kill(pid);
}
