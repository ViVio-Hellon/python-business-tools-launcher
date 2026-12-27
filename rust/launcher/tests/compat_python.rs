//! C1: いまの Python 版と同じデータを読み書きできるか (往復の試験)。
//!
//! 1. Python 版のコードで、設定DB・パスワード・配布先フォルダ・ツール管理マスタを作る
//! 2. Rust 版で読み、Python 版が読んだ内容と同じことを確かめる
//! 3. Rust 版が列を足して書いたあと、Python 版で読み・保存しても壊れず、Rust 版の列が消えないことを確かめる
//!
//! すべて一時フォルダーの中で行う (本物の設定DB・共有のマスタには触らない)。
//! Python が無い環境では飛ばす。ただし CI (環境変数 CI がある) では Python が無ければ失敗にする。

use std::path::{Path, PathBuf};
use std::process::Command;

use launcher::distribution::{self, PasswordState};
use launcher::master;
use launcher::placement::{default_local_root, Placement};
use launcher::settings::{Contract, Settings, Tool};
use serde_json::Value;

fn python() -> Option<String> {
    if let Ok(p) = std::env::var("BTL_PYTHON") {
        return Some(p);
    }
    for name in ["python3", "python"] {
        if Command::new(name).arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
            return Some(name.into());
        }
    }
    None
}

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("compat").join("python_side.py")
}

fn py(args: &[&str]) -> Value {
    let exe = python().expect("Python が要る");
    let out = Command::new(exe).arg(script()).args(args).env("PYTHONIOENCODING", "utf-8").output().unwrap();
    assert!(out.status.success(), "Python 側が失敗: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
}

struct Env {
    _dir: tempfile::TempDir,
    local: PathBuf,
    home: PathBuf,
}

fn env() -> Option<Env> {
    if python().is_none() {
        assert!(std::env::var("CI").is_err(), "CI では Python が要る");
        eprintln!("Python が無いので飛ばします");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("local");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&local).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    // 本物のローカルの領域を使っていないこと
    assert_ne!(local, default_local_root());
    Some(Env { _dir: dir, local, home })
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

#[test]
fn python_版が作ったデータを同じに読める() {
    let Some(e) = env() else { return };
    let made = py(&["make", e.local.to_str().unwrap(), e.home.to_str().unwrap()]);
    let p = Placement::new(&e.home, &e.local);
    assert_eq!(Path::new(&s(&made["settings_db"])), p.settings_db(), "設定DBの場所が同じ");
    assert_eq!(Path::new(&s(&made["password_file"])), p.password_file(), "パスワードの場所が同じ");

    // 設定DB: 読むだけで開き (表も列も足さない)、Python 版が読んだ値と同じ
    let db = Settings::open_read_only(&p.settings_db()).unwrap();
    let tools = db.all_tools(true).unwrap();
    let expected = made["tools"].as_array().unwrap();
    assert_eq!(tools.len(), expected.len());
    for (t, x) in tools.iter().zip(expected) {
        assert_eq!(t.app_id, s(&x["app_id"]));
        assert_eq!(t.display_name, s(&x["display_name"]));
        assert_eq!(t.order_no, x["order_no"].as_i64().unwrap());
        assert_eq!(t.start_command, s(&x["start_command"]), "全角の空白のある道もそのまま");
        assert_eq!(t.start_args, s(&x["start_args"]));
        assert_eq!(t.port, x["port"].as_i64().unwrap());
        assert_eq!(t.stop_method, s(&x["stop_method"]));
        assert_eq!(t.enabled, x["enabled"].as_bool().unwrap());
        assert_eq!(t.ui_mode, s(&x["ui_mode"]));
        assert_eq!(t.contract, Contract::Legacy, "旧版のデータは legacy");
    }
    assert_eq!(db.get_pc_setting("log_dir").unwrap(), s(&made["pc_settings"]["log_dir"]));
    assert_eq!(db.get_pc_setting("bar_position_idle").unwrap(), "center");
    assert_eq!(db.schema_version().unwrap(), "2");

    // パスワード: Python 版が書いた password.json を Rust 版で確かめる
    assert_eq!(distribution::password_state(&p.password_file()), PasswordState::Custom);
    assert!(distribution::verify_password(&p.password_file(), "abcd1234"));
    assert!(!distribution::verify_password(&p.password_file(), distribution::DEFAULT_PASSWORD));

    // 配布先フォルダ
    let dist = distribution::load_settings(&p.distribution_settings()).unwrap();
    let raw = made["distribution"]["tools"].as_array().unwrap();
    assert_eq!(dist.tools.len(), raw.len());
    assert_eq!(dist.tools[0].app_id, "nlm.all-tools");
    assert_eq!(dist.tools[0].start_command.as_deref(), raw[0]["start_command"].as_str());
    assert_eq!(dist.bar_position_idle, "center");
    assert_eq!(dist.bar_position_active, "bottom_left");
    assert_eq!(dist.log_dir, s(&made["pc_settings"]["log_dir"]));
    assert!(dist.tool_master.ends_with("共通"));

    // ツール管理マスタ (読むだけで開く)
    let m = master::read(&master::path_for(&dist.tool_master, &e.home)).unwrap();
    assert_eq!(master::path_for(&dist.tool_master, &e.home), Path::new(&s(&made["master"])));
    assert_eq!(m.tools.len(), 2);
    assert_eq!(m.tools[0].app_id, "nlm.all-tools");
    assert!(m.tools[0].candidates()[0].ends_with("日報\\Start.vbs"), "%DESKTOP% を展開する");
    assert!(!m.tools[0].candidates()[0].contains("%DESKTOP%"));
    // この端末の行: 両方合う行 > PC 名だけの行 > どちらも空欄
    let both = m.row_for("xfa-line", "NLM-NGY-240601").unwrap();
    assert_eq!(both.login_id, "xfa-line");
    assert_eq!(m.tools_of(both).len(), 1);
    let pc_only = m.row_for("someone", "nlm-ngy-240601").unwrap();
    assert_eq!(pc_only.login_id, "", "PC 名は大文字小文字を問わない");
    assert_eq!(m.tools_of(pc_only).len(), 2);
    let any = m.row_for("someone", "OTHER-PC").unwrap();
    assert_eq!(any.pc_name, "");
}

#[test]
fn rust_版が書いても_python_版は読めて_足した列は消えない() {
    let Some(e) = env() else { return };
    let (l, h) = (e.local.to_str().unwrap(), e.home.to_str().unwrap());
    py(&["make", l, h]);
    let p = Placement::new(&e.home, &e.local);

    // Rust 版で開いて列を足し、契約 v1 のツールを足す。写しも取る
    let db = Settings::open(&p.settings_db()).unwrap();
    let backup = db.backup(&p).unwrap();
    assert!(backup.starts_with(p.backup_dir()) && backup.exists());
    let mut v1 = Tool::new("all-lines-graph-analysis", "全ライン グラフ分析");
    v1.contract = Contract::V1;
    v1.launch_mode = "browser".into();
    v1.start_command = "C:\\Tools\\graph\\graph.exe".into();
    v1.start_args = "--browser".into(); // 旧版に戻したときも、ブラウザー版で起動するように
    db.save(&v1).unwrap();
    let mut legacy = db.get("nlm.db-viewer").unwrap().unwrap();
    legacy.display_name = "DBビューア (Rust 版で直した)".into();
    db.save(&legacy).unwrap();
    db.set_pc_setting("bar_position_active", "bottom_left").unwrap();
    drop(db);

    // Python 版 (旧版) で読む: 壊れていない・新しいツールも見える・schema_version は 2 のまま
    let back = py(&["read", l, h]);
    assert_eq!(s(&back["schema_version"]), "2");
    let names: Vec<String> = back["tools"].as_array().unwrap().iter().map(|t| s(&t["display_name"])).collect();
    assert!(names.contains(&"DBビューア (Rust 版で直した)".to_string()));
    let graph = back["tools"].as_array().unwrap().iter().find(|t| t["app_id"] == "all-lines-graph-analysis").unwrap();
    assert_eq!(s(&graph["start_args"]), "--browser");
    assert_eq!(graph["port"].as_i64(), Some(0), "契約 v1 の行に固定ポートを入れない");

    // 旧版の［保存］で同じ行を直しても、Rust 版の列 (契約の版・モード) は消えない
    py(&["touch", l, h, "all-lines-graph-analysis", "全ライン グラフ分析 (旧版で直した)"]);
    let db = Settings::open_read_only(&p.settings_db()).unwrap();
    let t = db.get("all-lines-graph-analysis").unwrap().unwrap();
    assert_eq!(t.display_name, "全ライン グラフ分析 (旧版で直した)");
    assert_eq!(t.contract, Contract::V1, "旧版の保存で契約の版が消えない");
    assert_eq!(t.launch_mode, "browser");
}

#[test]
fn rust_版が変えたパスワードを_python_版が確かめられる() {
    let Some(e) = env() else { return };
    let (l, h) = (e.local.to_str().unwrap(), e.home.to_str().unwrap());
    py(&["make", l, h]);
    let p = Placement::new(&e.home, &e.local);
    distribution::set_password(&p.password_file(), "zyxw9876").unwrap();
    assert_eq!(py(&["verify", l, h, "zyxw9876"])["ok"], Value::Bool(true));
    assert_eq!(py(&["verify", l, h, "abcd1234"])["ok"], Value::Bool(false));
}

#[test]
fn 配布先フォルダからまだ無いツールだけ入れる() {
    let Some(e) = env() else { return };
    let (l, h) = (e.local.to_str().unwrap(), e.home.to_str().unwrap());
    py(&["make", l, h]);
    let p = Placement::new(&e.home, &e.local);
    // 別の端末 (ローカルが空) で、Rust 版が配布先フォルダから取り込む
    let other = e.local.with_file_name("local2");
    let p2 = Placement::new(&e.home, &other);
    let dist = distribution::load_settings(&p.distribution_settings()).unwrap();
    let db = Settings::open(&p2.settings_db()).unwrap();
    let added = db.seed_from_distribution(&dist.tools, &e.home).unwrap();
    assert_eq!(added, vec!["nlm.all-tools", "nlm.db-viewer", "neon"]);
    let t = db.get("nlm.all-tools").unwrap().unwrap();
    assert!(t.start_command.contains("コイルライン用\u{3000}包装仕様表示"), "実在する起動ファイルを入れる: {}", t.start_command);
    let neon = db.get("neon").unwrap().unwrap();
    assert_eq!(neon.start_command, "", "実在しない起動ファイルは入れない");
    // この端末で消したツールは、次の取り込みで復活しない
    db.delete("nlm.db-viewer").unwrap();
    assert!(db.seed_from_distribution(&dist.tools, &e.home).unwrap().is_empty());
    assert!(db.get("nlm.db-viewer").unwrap().is_none());
    // 同じことを Python 版の初期化でもしても、消したツールは戻らない
    drop(db);
    let back = py(&["read", other.to_str().unwrap(), h]);
    assert!(!back["tools"].as_array().unwrap().iter().any(|t| t["app_id"] == "nlm.db-viewer"));
}
