//! C2: いまの Python 版と Rust 版で、legacy のツールの起動・停止・引き継ぎの結果が同じか。
//! 比べる本体は rust/compat/compare_legacy.py (同じ設定DB・同じ偽ツールを両方で動かす)。
//! Python が無い環境では飛ばす。CI (環境変数 CI がある) では Python が無ければ失敗にする。
use std::path::Path;
use std::process::Command;

#[test]
fn python_版と同じ結果になる() {
    let python = std::env::var("BTL_PYTHON").ok().or_else(|| {
        ["python3", "python"].iter().find(|n| {
            Command::new(n).arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
        }).map(|s| s.to_string())
    });
    let Some(python) = python else {
        assert!(std::env::var("CI").is_err(), "CI では Python が要る");
        eprintln!("Python が無いので飛ばします");
        return;
    };
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("compat").join("compare_legacy.py");
    let out = Command::new(python)
        .arg(script)
        .arg(env!("CARGO_BIN_EXE_launcher-cli"))
        .env("PYTHONIOENCODING", "utf-8")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    println!("{stdout}");
    assert!(out.status.success(), "Python 版と結果が違う:\n{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("\"differ\": 0"));
}
