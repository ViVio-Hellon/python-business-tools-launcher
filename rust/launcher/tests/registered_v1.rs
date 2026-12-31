//! C3: 設定DB に「契約 v1」で登録したツールを、ランチャー (launcher-cli) が契約どおりに動かすか。
//! 起動 (ready・URL の確かめ) → 記録 (running.json に契約の版・PID の起動時刻) → 状態 → 引き継ぎ → 停止。
//! ツールの EXE の代わりに、偽ツールを呼ぶ小さな起動ファイル (Windows は .bat、ほかはシェル) を登録する。
use std::path::{Path, PathBuf};
use std::process::Command;

use launcher::placement::Placement;
use launcher::settings::{Contract, Settings, Tool};
use serde_json::Value;

fn python() -> Option<String> {
    if let Ok(p) = std::env::var("BTL_PYTHON") {
        return Some(p);
    }
    ["python3", "python"].iter()
        .find(|n| Command::new(n).arg("--version").output().map(|o| o.status.success()).unwrap_or(false))
        .map(|s| s.to_string())
}

/// `extra` は偽ツールへ足す引数 (窓だけのツールは `--desktop-only`)
fn wrapper(dir: &Path, python: &str, app_id: &str, extra: &str) -> PathBuf {
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("contract").join("fakes").join("fake_tool.py");
    if cfg!(windows) {
        let p = dir.join("tool.bat");
        std::fs::write(&p, format!("@echo off\r\n\"{python}\" \"{}\" --behavior ok --app-id {app_id} {extra} %*\r\nexit /b %errorlevel%\r\n", fake.display())).unwrap();
        p
    } else {
        let p = dir.join("tool.sh");
        std::fs::write(&p, format!("#!/bin/sh\nexec '{python}' '{}' --behavior ok --app-id {app_id} {extra} \"$@\"\n", fake.display())).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    }
}

fn cli(p: &Placement, state: &Path, args: &[&str]) -> Value {
    cli_env(p, state, args, &[])
}

fn cli_env(p: &Placement, state: &Path, args: &[&str], envs: &[(&str, &str)]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_launcher-cli"))
        .arg("--home").arg(&p.home).arg("--local").arg(&p.local).args(args)
        .env("FAKE_TOOL_STATE_DIR", state).env("PYTHONIOENCODING", "utf-8").envs(envs.iter().cloned())
        .output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(text.lines().last().unwrap_or("{}")).unwrap_or_else(|_| panic!("{text} / {}", String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn 契約_v1_で登録したツールを契約どおりに動かす() {
    let Some(python) = python() else {
        assert!(std::env::var("CI").is_err(), "CI では Python が要る");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let p = Placement::new(dir.path().join("home"), dir.path().join("local"));
    let state = dir.path().join("fakestate");
    std::fs::create_dir_all(&state).unwrap();
    let mut t = Tool::new("all-lines-graph-analysis", "全ライン グラフ分析");
    t.contract = Contract::V1;
    t.launch_mode = "browser".into();
    t.start_command = wrapper(dir.path(), &python, &t.app_id, "").to_string_lossy().into_owned();
    Settings::open(&p.settings_db()).unwrap().save(&t).unwrap();

    let started = cli(&p, &state, &["start", &t.app_id, "--timeout", "30"]);
    assert_eq!(started["ok"], true, "{started}");
    assert_eq!(started["contract"], "1");
    let url = started["url"].as_str().unwrap().to_string();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");

    // 記録: 契約の版・モード・PID の起動時刻 (旧版も読める形)
    let records = launcher::runstate::read_all(&p.running_state());
    let r = records.get(&t.app_id).expect("記録が無い");
    assert_eq!((r.contract.as_str(), r.mode.as_str(), r.port), ("1", "browser", 0));
    assert!(r.pid_started != 0, "PID の起動時刻を残す");

    let status = cli(&p, &state, &["status", &t.app_id]);
    assert_eq!((status["state"].as_str(), status["code"].as_i64()), (Some("ready"), Some(0)));
    // 再起動したランチャーの引き継ぎ (--status で確かめる)
    let adopted = cli(&p, &state, &["adopt"]);
    assert!(adopted["adopted"].as_array().unwrap().iter().any(|a| a["app_id"] == t.app_id.as_str()));
    let stopped = cli(&p, &state, &["stop", &t.app_id]);
    assert_eq!((stopped["stopped"].as_bool(), stopped["method"].as_str()), (Some(true), Some("--stop")), "{stopped}");
    assert!(launcher::runstate::read_all(&p.running_state()).get(&t.app_id).is_none(), "止めたら記録を消す");
    assert_eq!(cli(&p, &state, &["status", &t.app_id])["code"].as_i64(), Some(1));
}

/// 窓だけのツール (photo-cleaner・Ainputcollect の形): 登録 → 起動 → もう一度 → 引き継ぎ → 停止 → 処理中で断られる → 強制終了
#[test]
fn 窓だけのツールも新方式で登録して起動と停止ができる() {
    let Some(python) = python() else {
        assert!(std::env::var("CI").is_err(), "CI では Python が要る");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let p = Placement::new(dir.path().join("home"), dir.path().join("local"));
    let state = dir.path().join("fakestate");
    std::fs::create_dir_all(&state).unwrap();
    let id = "photo-cleaner";
    let exe = wrapper(dir.path(), &python, id, "--desktop-only").to_string_lossy().into_owned();
    let run = |args: &[&str]| cli(&p, &state, args);

    let registered = run(&["register", id, "Photo Cleaner", &exe, "--contract", "1", "--mode", "desktop"]);
    assert_eq!((registered["contract"].as_str(), registered["mode"].as_str()), (Some("1"), Some("desktop")), "{registered}");

    let started = run(&["start", id, "--timeout", "30"]);
    assert_eq!((started["ok"].as_bool(), started["adopted"].as_bool()), (Some(true), Some(false)), "{started}");
    assert_eq!(started["url"], "", "窓だけのツールに URL は無い");
    let records = launcher::runstate::read_all(&p.running_state());
    let r = records.get(id).expect("記録が無い");
    assert_eq!((r.contract.as_str(), r.mode.as_str(), r.port), ("1", "desktop", 0));

    let again = run(&["start", id, "--timeout", "30"]);
    assert_eq!((again["ok"].as_bool(), again["adopted"].as_bool()), (Some(true), Some(true)), "{again}");
    assert_eq!(again["pid"], started["pid"]);
    assert_eq!(run(&["status", id])["code"].as_i64(), Some(0));
    assert!(run(&["adopt"])["adopted"].as_array().unwrap().iter().any(|a| a["app_id"] == id));
    let stopped = run(&["stop", id]);
    assert_eq!((stopped["stopped"].as_bool(), stopped["method"].as_str()), (Some(true), Some("--stop")), "{stopped}");
    assert_eq!(run(&["status", id])["code"].as_i64(), Some(1));

    // 処理中: ふつうの停止は断られて動き続け、強制なら止まる
    let busy = cli_env(&p, &state, &["start", id, "--timeout", "30"], &[("LAUNCHER_CONTRACT_TEST_BUSY", "1")]);
    assert_eq!(busy["ok"], true, "{busy}");
    let refused = run(&["stop", id]);
    assert_eq!((refused["stopped"].as_bool(), refused["refused"].as_bool()), (Some(false), Some(true)), "{refused}");
    assert_eq!(run(&["status", id])["code"].as_i64(), Some(0));
    assert_eq!(run(&["stop", id, "--force"])["stopped"], true);
    assert_eq!(run(&["status", id])["code"].as_i64(), Some(1));

    // まちがえてブラウザ版で登録したとき: 待ち続けず、理由を出して失敗し、何も残さない
    run(&["register", id, "Photo Cleaner", &exe, "--contract", "1", "--mode", "browser"]);
    let wrong = run(&["start", id, "--timeout", "30"]);
    assert_eq!(wrong["ok"], false, "{wrong}");
    assert!(wrong["message"].as_str().unwrap().contains("ブラウザ版はありません"), "{wrong}");
    assert_eq!(run(&["status", id])["code"].as_i64(), Some(1));
}
