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

fn wrapper(dir: &Path, python: &str, app_id: &str) -> PathBuf {
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("contract").join("fakes").join("fake_tool.py");
    if cfg!(windows) {
        let p = dir.join("tool.bat");
        std::fs::write(&p, format!("@echo off\r\n\"{python}\" \"{}\" --behavior ok --app-id {app_id} %*\r\nexit /b %errorlevel%\r\n", fake.display())).unwrap();
        p
    } else {
        let p = dir.join("tool.sh");
        std::fs::write(&p, format!("#!/bin/sh\nexec '{python}' '{}' --behavior ok --app-id {app_id} \"$@\"\n", fake.display())).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    }
}

fn cli(p: &Placement, state: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_launcher-cli"))
        .arg("--home").arg(&p.home).arg("--local").arg(&p.local).args(args)
        .env("FAKE_TOOL_STATE_DIR", state).env("PYTHONIOENCODING", "utf-8")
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
    t.start_command = wrapper(dir.path(), &python, &t.app_id).to_string_lossy().into_owned();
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
