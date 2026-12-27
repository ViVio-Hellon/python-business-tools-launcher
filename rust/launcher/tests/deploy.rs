//! C6: 版ごとのフォルダーへの写し・current.txt・前の版での起動 (一時フォルダーの「ホーム」と「ローカル」だけ)。
//! Rust 版の決め方 (`deploy::prepare`) を確かめ、Windows では下書きの rust/deploy/Start.vbs を cscript で動かして、
//! **同じ場面で同じ起動のしかたになる**ことを確かめる。本番の Start.vbs と共有フォルダーには触らない。
use std::path::Path;

use launcher::deploy::{self, Current, Plan};
use launcher::placement::Placement;

struct World {
    _dir: tempfile::TempDir,
    p: Placement,
}

/// ホームの名前に全角の空白と日本語を入れる (共有フォルダーの名前と同じ形)
fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let p = Placement::new(dir.path().join("共有").join("業務ツール統合ランチャー\u{3000}試験"), dir.path().join("local"));
    std::fs::create_dir_all(p.shared_app_dir()).unwrap();
    World { _dir: dir, p }
}

/// 共有に版を置く (launcher.exe は中身の違う小さなファイル。exe を差し替えるなら `exe` を渡す)
fn put_version(p: &Placement, version: &str, exe: Option<&Path>) {
    let d = p.source_dir_for_version(version);
    std::fs::create_dir_all(d.join("LICENSES-slint")).unwrap();
    match exe {
        Some(e) => { std::fs::copy(e, d.join("launcher.exe")).unwrap(); }
        None => std::fs::write(d.join("launcher.exe"), format!("exe {version}")).unwrap(),
    }
    std::fs::write(d.join("launcher-waiter.exe"), "waiter").unwrap();
    std::fs::write(d.join("LICENSES-slint").join("LICENSE.md"), "license").unwrap();
    deploy::write_manifest(&d).unwrap();
}

fn set_current(p: &Placement, text: &str) {
    std::fs::write(p.current_version_file(), text).unwrap();
}

#[test]
fn current_txt_を読む() {
    let w = world();
    assert!(matches!(deploy::read_current(&w.p), Current::Unreadable(_)), "無い");
    set_current(&w.p, "\u{feff}2.0.0\r\n");
    assert_eq!(deploy::read_current(&w.p), Current::Version("2.0.0".into()));
    set_current(&w.p, "Python\n");
    assert_eq!(deploy::read_current(&w.p), Current::Python);
    set_current(&w.p, "..\\..\\evil");
    assert!(matches!(deploy::read_current(&w.p), Current::Unreadable(_)), "道を外へ出す名前は読まない");
    set_current(&w.p, "");
    assert!(matches!(deploy::read_current(&w.p), Current::Unreadable(_)));
}

#[test]
fn 写してから起動し_2回目は写さない() {
    let w = world();
    put_version(&w.p, "2.0.0", None);
    set_current(&w.p, "2.0.0");
    let plan = deploy::prepare(&w.p);
    let local = w.p.local_app_dir().join("2.0.0");
    assert_eq!(plan, Plan::Run { version: "2.0.0".into(), exe: local.join(deploy::EXE), home: w.p.home.clone() });
    assert!(deploy::sizes_match(&local).is_ok() && deploy::verify_contents(&local).is_ok());
    assert!(local.join("LICENSES-slint").join("LICENSE.md").is_file(), "下のフォルダーも写す");
    assert_eq!(std::fs::read_to_string(w.p.last_home_file()).unwrap(), w.p.home.to_string_lossy());
    // 2回目: 写し終えていれば写さない (共有の元を消しても起動できる)
    std::fs::remove_dir_all(w.p.source_dir_for_version("2.0.0")).unwrap();
    assert!(matches!(deploy::prepare(&w.p), Plan::Run { .. }));
    assert!(!leftover_tmp(&w.p));
}

fn leftover_tmp(p: &Placement) -> bool {
    std::fs::read_dir(p.local_app_dir()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains(".tmp-"))
}

#[test]
fn 写せないときは写しかけを消して前の版で起動する() {
    let w = world();
    put_version(&w.p, "2.0.0", None);
    set_current(&w.p, "2.0.0");
    assert!(matches!(deploy::prepare(&w.p), Plan::Run { .. }));
    // 新しい版が壊れている (manifest とファイルの大きさが合わない)
    put_version(&w.p, "2.0.1", None);
    std::fs::write(w.p.source_dir_for_version("2.0.1").join("launcher.exe"), "short").unwrap();
    set_current(&w.p, "2.0.1");
    let plan = deploy::prepare(&w.p);
    let Plan::Offline { version, home, reason, .. } = plan else { panic!("{plan:?}") };
    assert_eq!((version.as_str(), home), ("2.0.0", w.p.home.clone()));
    assert!(reason.contains("2.0.1"), "{reason}");
    assert!(!w.p.local_app_dir().join("2.0.1").exists(), "壊れた版を <版> の名前にしない");
    assert!(!leftover_tmp(&w.p), "写しかけを残さない");
}

#[test]
fn 共有につながらないときは最後のホームで前の版を起動する() {
    let w = world();
    for v in ["2.0.9", "2.0.10"] {
        put_version(&w.p, v, None);
        set_current(&w.p, v);
        assert!(matches!(deploy::prepare(&w.p), Plan::Run { .. }));
    }
    // 写しかけ (名前が <版> でない) は数えない
    std::fs::create_dir_all(w.p.local_app_dir().join("2.0.11.tmp-1")).unwrap();
    let offline = Placement::new(w.p.home.parent().unwrap().join("つながらない"), w.p.local.clone());
    let plan = deploy::prepare(&offline);
    let Plan::Offline { version, home, exe, .. } = plan else { panic!("{plan:?}") };
    assert_eq!(version, "2.0.10", "数として最も新しい版");
    assert_eq!(home, w.p.home, "最後に使ったホーム");
    assert_eq!(exe, w.p.local_app_dir().join("2.0.10").join(deploy::EXE));
    // 前の版も無ければ起動できない
    let empty = world();
    assert!(matches!(deploy::prepare(&empty.p), Plan::Nothing { .. }));
}

#[test]
fn python_と書けば_python_版() {
    let w = world();
    set_current(&w.p, "python");
    assert_eq!(deploy::prepare(&w.p), Plan::Python);
}

#[test]
fn 中身が違えばローカルの写しを消す_共有の元は消さない() {
    let w = world();
    put_version(&w.p, "2.0.0", None);
    set_current(&w.p, "2.0.0");
    deploy::prepare(&w.p);
    let local = w.p.local_app_dir().join("2.0.0");
    assert!(deploy::self_check(&w.p, &local).is_ok());
    // 大きさは同じで中身が違う (Start.vbs の大きさの確かめでは見つからない)
    std::fs::write(local.join("launcher.exe"), "exe 9.9.9").unwrap();
    let err = deploy::self_check(&w.p, &local).unwrap_err();
    assert!(err.contains("launcher.exe"), "{err}");
    assert!(!local.exists(), "ローカルの写しを消す (次の起動で写し直す)");
    let source = w.p.source_dir_for_version("2.0.0");
    std::fs::write(source.join("launcher.exe"), "exe 9.9.9").unwrap();
    assert!(deploy::self_check(&w.p, &source).is_err());
    assert!(source.exists(), "共有の版は消さない");
}

#[test]
fn 古い版を消す_動いている版と1つ前は残す() {
    let w = world();
    for v in ["2.0.0", "2.0.1", "2.0.2", "2.0.3"] {
        put_version(&w.p, v, None);
        set_current(&w.p, v);
        deploy::prepare(&w.p);
    }
    std::fs::create_dir_all(w.p.local_app_dir().join("2.0.4.tmp-1")).unwrap();
    let removed = deploy::prune(&w.p, "2.0.2");
    assert_eq!(removed, vec!["2.0.0", "2.0.3", "2.0.4.tmp-1"]);
    assert_eq!(deploy::complete_local_versions(&w.p), vec!["2.0.2", "2.0.1"]);
}

#[test]
fn 新しい版があるか() {
    let w = world();
    set_current(&w.p, "2.0.1");
    assert_eq!(deploy::newer_version(&w.p, "2.0.0"), Some("2.0.1".into()));
    assert_eq!(deploy::newer_version(&w.p, "2.0.1"), None);
    std::fs::remove_file(w.p.current_version_file()).unwrap();
    assert_eq!(deploy::newer_version(&w.p, "2.0.1"), None, "読めないときは知らせない");
}

// ---- Windows: 下書きの Start.vbs を cscript で動かす ---------------------------------
#[cfg(windows)]
mod start_vbs {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::{Duration, Instant};

    fn recorder() -> PathBuf {
        // cargo test は examples も作る (配らない試験用の偽の launcher.exe)
        let exe = PathBuf::from(env!("CARGO_BIN_EXE_launcher-cli"));
        let p = exe.parent().unwrap().join("examples").join("record_args.exe");
        assert!(p.is_file(), "examples/record_args.exe が無い: {}", p.display());
        p
    }

    /// Start.vbs をホームに置いて動かし、起動された EXE と引数を返す (起動しなければ None)
    fn run(w: &World) -> (i32, String, Option<serde_json::Value>) {
        let vbs = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("deploy").join("Start.vbs");
        std::fs::create_dir_all(&w.p.home).unwrap();
        let here = w.p.home.join("Start.vbs");
        std::fs::copy(vbs, &here).unwrap();
        let record = w.p.local.parent().unwrap().join("record.json");
        let _ = std::fs::remove_file(&record);
        let out = Command::new("cscript").arg("//nologo").arg(&here)
            .env("BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR", &w.p.local)
            .env("BTL_START_NO_DIALOG", "1")
            .env("BTL_RECORD_ARGS_TO", &record)
            .output().unwrap();
        let code = out.status.code().unwrap_or(-1);
        let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
        let end = Instant::now() + Duration::from_secs(10);
        while code == 0 && !record.exists() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
        }
        let rec = std::fs::read_to_string(&record).ok().map(|t| serde_json::from_str(&t).unwrap());
        (code, text, rec)
    }

    fn args(rec: &serde_json::Value) -> Vec<String> {
        rec["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect()
    }

    fn same_path(a: &str, b: &Path) -> bool {
        PathBuf::from(a).canonicalize().ok() == b.canonicalize().ok()
    }

    #[test]
    fn start_vbs_は_rust_版と同じ起動のしかたをする() {
        let w = world();
        put_version(&w.p, "2.0.0", Some(&recorder()));
        set_current(&w.p, "2.0.0");
        // 1. 写して起動
        let (code, text, rec) = run(&w);
        let rec = rec.unwrap_or_else(|| panic!("起動しない ({code}): {text}"));
        let local = w.p.local_app_dir().join("2.0.0");
        assert!(same_path(rec["exe"].as_str().unwrap(), &local.join("launcher.exe")), "{rec}");
        assert_eq!(args(&rec), vec!["--home".to_string(), w.p.home.to_string_lossy().into_owned()]);
        assert!(deploy::verify_contents(&local).is_ok(), "写した中身が manifest と合う");
        assert!(deploy::self_check(&w.p, &local).is_ok());
        // last_home.txt (Start.vbs は BOM 付きで書く) を Rust 版が読める
        let offline = Placement::new(w.p.home.parent().unwrap().join("つながらない"), w.p.local.clone());
        let Plan::Offline { home, .. } = deploy::prepare(&offline) else { panic!() };
        assert_eq!(home, w.p.home);

        // 2. 壊れた新しい版 → 前の版を --offline で
        put_version(&w.p, "2.0.1", Some(&recorder()));
        std::fs::write(w.p.source_dir_for_version("2.0.1").join("launcher-waiter.exe"), "x").unwrap();
        set_current(&w.p, "2.0.1");
        let (_, text, rec) = run(&w);
        let rec = rec.unwrap_or_else(|| panic!("{text}"));
        assert!(same_path(rec["exe"].as_str().unwrap(), &local.join("launcher.exe")), "{rec}");
        assert_eq!(args(&rec)[2], "--offline");
        assert!(!w.p.local_app_dir().join("2.0.1").exists());
        assert!(!leftover_tmp(&w.p), "写しかけを残さない");
        assert!(matches!(deploy::prepare(&w.p), Plan::Offline { version, .. } if version == "2.0.0"), "Rust 版も同じ");

        // 3. current.txt が読めない (共有につながらない) → 前の版を最後のホームで
        std::fs::remove_file(w.p.current_version_file()).unwrap();
        let (_, text, rec) = run(&w);
        let rec = rec.unwrap_or_else(|| panic!("{text}"));
        assert_eq!(args(&rec), vec!["--home".to_string(), w.p.home.to_string_lossy().into_owned(), "--offline".into()]);

        // 4. 前の版も無い → 起動せず、つながらないと知らせる
        std::fs::remove_dir_all(w.p.local_app_dir()).unwrap();
        let (code, text, rec) = run(&w);
        assert!(rec.is_none() && code == 3, "{code} {text}");
    }

    #[test]
    fn start_vbs_は数として新しい版を選ぶ() {
        let w = world();
        for v in ["2.0.9", "2.0.10"] {
            put_version(&w.p, v, Some(&recorder()));
            set_current(&w.p, v);
            assert!(run(&w).2.is_some());
        }
        std::fs::remove_file(w.p.current_version_file()).unwrap();
        let rec = run(&w).2.unwrap();
        assert!(same_path(rec["exe"].as_str().unwrap(), &w.p.local_app_dir().join("2.0.10").join("launcher.exe")), "{rec}");
    }
}
