//! C3: 連携契約 v1 の起動・通知・状態確認・停止・引き継ぎを、試験用の偽ツール 4 種
//! (contract/fakes/fake_tool.py の ok / silent / busy / crash) で確かめる。
//! contract/contract_check.ps1 の確かめる項目を、ランチャーの側から同じ順に通す:
//!   両モードの起動 / ready の形 / URL と health の一致 / 2つ目の起動 / 別モードの起動 /
//!   処理中の --stop が3 / --force / 標準出力を閉じてもツールが生きている / 停止後にプロセスが残らない
//! (「デスクトップ版が待ち受けない」は contract_check.ps1 が Windows の Actions で確かめる)
//! Python が無い環境では飛ばす。CI では Python が無ければ失敗にする。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use launcher::contract::{self, LaunchResult, Mode, Spec, StopKind};
use launcher::process;

fn python() -> Option<String> {
    if let Ok(p) = std::env::var("BTL_PYTHON") {
        return Some(p);
    }
    ["python3", "python"]
        .iter()
        .find(|n| Command::new(n).arg("--version").output().map(|o| o.status.success()).unwrap_or(false))
        .map(|s| s.to_string())
}

fn fake() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("contract").join("fakes").join("fake_tool.py")
}

struct Fake {
    state: tempfile::TempDir,
    python: String,
    app_id: String,
}

impl Fake {
    fn new(name: &str) -> Option<Self> {
        let Some(python) = python() else {
            assert!(std::env::var("CI").is_err(), "CI では Python が要る");
            eprintln!("Python が無いので飛ばします");
            return None;
        };
        Some(Self { state: tempfile::tempdir().unwrap(), python, app_id: format!("fake.{name}") })
    }
    fn spec(&self, behavior: &str, mode: Mode) -> Spec {
        Spec {
            app_id: self.app_id.clone(),
            program: PathBuf::from(&self.python),
            prefix: vec![fake().to_string_lossy().into_owned(), "--behavior".into(), behavior.into(), "--app-id".into(), self.app_id.clone()],
            mode,
            envs: vec![
                ("FAKE_TOOL_STATE_DIR".into(), self.state.path().to_string_lossy().into_owned()),
                ("PYTHONIOENCODING".into(), "utf-8".into()),
            ],
            window_probe: contract::real_window_probe(),
        }
    }
    fn cleanup(&self) {
        contract::stop(&self.spec("ok", Mode::Desktop), true);
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn wait_gone(pid: u32) -> bool {
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        if !process::alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn both_modes(mode: Mode) {
    let Some(f) = Fake::new(mode.as_str()) else { return };
    let spec = f.spec("ok", mode);

    // 起動と ready の形 (ブラウザー版は URL と health も確かめ済みで返る)
    let (r, first) = contract::launch(&spec, Duration::from_secs(20), None).unwrap();
    let LaunchResult::Ready { pid, url, reused, confirmed, .. } = r.clone() else { panic!("ready ではない: {r:?}") };
    assert!(confirmed && !reused && pid != 0);
    match mode {
        Mode::Browser => assert!(url.starts_with("http://127.0.0.1:"), "{url}"),
        Mode::Desktop => assert!(url.is_empty(), "デスクトップ版は URL を出さない"),
    }

    // --status
    let s = contract::status(&spec);
    assert_eq!((s.code, s.state.as_str(), s.pid), (Some(0), "ready", pid));

    // 2つ目の起動 (同じモード): 動いている方の ready (reused) を出して 0 で終わる
    let (r2, mut second) = contract::launch(&spec, Duration::from_secs(20), None).unwrap();
    assert!(matches!(r2, LaunchResult::Ready { reused: true, pid: p, .. } if p == pid), "{r2:?}");
    assert_eq!(second.child.wait().unwrap().code(), Some(0));

    // 別モードの起動: already_running_other_mode のエラー
    let other = f.spec("ok", if mode == Mode::Desktop { Mode::Browser } else { Mode::Desktop });
    let (r3, mut third) = contract::launch(&other, Duration::from_secs(20), None).unwrap();
    assert!(matches!(&r3, LaunchResult::Error { code, .. } if code == "already_running_other_mode"), "{r3:?}");
    assert_ne!(third.child.wait().unwrap().code(), Some(0));

    // ランチャーが先に終わった (標準出力を閉じた) 場面: ツールは動き続け、--status は 0
    drop(first);
    std::thread::sleep(Duration::from_millis(800));
    assert!(process::alive(pid), "標準出力を閉じたらツールが終わった");
    assert_eq!(contract::status(&spec).code, Some(0));

    // 引き継ぎ: 再起動したランチャーは --status で引き継ぐ
    let adopted = contract::adopt(&spec).expect("引き継げない");
    assert_eq!(adopted.pid, pid);

    // --stop: 0・1 行目が理由の文・プロセスが残らない
    let stop = contract::stop(&spec, false);
    assert_eq!(stop.kind, StopKind::Stopped, "{stop:?}");
    assert!(!stop.reason.is_empty() && !stop.reason.starts_with('{'), "1 行目が理由の文: {}", stop.reason);
    assert!(wait_gone(pid), "停止後にプロセスが残った");
    assert_eq!(contract::status(&spec).code, Some(1));
    assert_eq!(contract::stop(&spec, false).kind, StopKind::Stopped, "動いていないときの --stop も 0");
}

#[test]
fn デスクトップ版() {
    both_modes(Mode::Desktop);
}

#[test]
fn ブラウザー版() {
    both_modes(Mode::Browser);
}

#[test]
fn 処理中は3で断られ_強制終了で止まる() {
    let Some(f) = Fake::new("busy") else { return };
    let mut spec = f.spec("ok", Mode::Browser);
    // 試験のときだけ処理中にする方法 (§9)
    spec.envs.push(("LAUNCHER_CONTRACT_TEST_BUSY".into(), "1".into()));
    let (r, _l) = contract::launch(&spec, Duration::from_secs(20), None).unwrap();
    let LaunchResult::Ready { pid, .. } = r else { panic!("{r:?}") };
    let s = contract::status(&spec);
    assert_eq!((s.code, s.state.as_str()), (Some(0), "busy"), "処理中も「使える」(0)");
    let refused = contract::stop(&spec, false);
    assert_eq!(refused.kind, StopKind::Refused);
    assert_eq!(refused.code, Some(3));
    assert!(refused.reason.contains("実行中"), "{}", refused.reason);
    assert!(process::alive(pid), "処理中なのに止まった (画面も残す)");
    let forced = contract::stop(&spec, true);
    assert_eq!(forced.kind, StopKind::Stopped);
    assert!(wait_gone(pid));
}

#[test]
fn 応答なしは時間切れにして_起動したプロセスを残さない() {
    let Some(f) = Fake::new("silent") else { return };
    let spec = f.spec("silent", Mode::Browser);
    let (r, l) = contract::launch(&spec, Duration::from_secs(3), None).unwrap();
    assert_eq!(r, LaunchResult::Timeout);
    assert!(wait_gone(l.child.id()), "時間切れのプロセスを放置した");
}

#[test]
fn 途中で落ちるツールは起動失敗() {
    let Some(f) = Fake::new("crash") else { return };
    let spec = f.spec("crash", Mode::Desktop);
    let (r, _l) = contract::launch(&spec, Duration::from_secs(10), None).unwrap();
    assert_eq!(r, LaunchResult::Exited(Some(1)), "ready も error も無く 1 で終わった");
}
