//! C4: 専用プロファイルのブラウザー画面を、偽ブラウザー (rust/compat/fake_browser.py) で確かめる。
//! 起動行 (--app・--user-data-dir=<ローカル>/browser/<app_id>)・2枚目を開かない・閉じたら子も残らない・
//! 「閉じて」に応じない画面は確かめてから止める・番号の合わない記録では触らない・Chromium 系が無ければ既定へ。
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use launcher::browser::{self, BrowserConfig};
use launcher::placement::Placement;
use launcher::process::{self, Identity};

fn python() -> Option<PathBuf> {
    let name = std::env::var("BTL_PYTHON").ok().or_else(|| {
        ["python3", "python"].iter()
            .find(|n| Command::new(n).arg("--version").output().map(|o| o.status.success()).unwrap_or(false))
            .map(|s| s.to_string())
    });
    if name.is_none() {
        assert!(std::env::var("CI").is_err(), "CI では Python が要る");
    }
    name.map(PathBuf::from)
}

fn script() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("compat").join("fake_browser.py").to_string_lossy().into_owned()
}

fn wait<F: Fn() -> bool>(f: F, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn args_of(profile: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&std::fs::read_to_string(profile.join("args.json")).ok()?).ok()
}

const URL: &str = "http://127.0.0.1:5432/";

#[test]
fn 専用プロファイルで開き_2枚目を開かず_閉じたら子も残らない() {
    let Some(py) = python() else { return };
    let dir = tempfile::tempdir().unwrap();
    let p = Placement::new(dir.path().join("home"), dir.path().join("local"));
    let defaults = Cell::new(0);
    let default = |_: &str| { defaults.set(defaults.get() + 1); true };
    let cfg = BrowserConfig::default();
    let s = browser::open_with_prefix(&p, &cfg, "nlm.db-viewer", URL, None, Some(&py), &[script()], &default);
    assert!(s.closable, "{s:?}");
    assert_eq!(defaults.get(), 0, "既定のブラウザーへは渡さない");
    let profile = p.local.join("browser").join("nlm.db-viewer");
    assert_eq!(s.profile, profile);
    assert!(wait(|| args_of(&profile).is_some(), 15), "偽ブラウザーが起きない");
    let a = args_of(&profile).unwrap();
    let list: Vec<String> = a["args"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    assert!(list.contains(&format!("--app={URL}")), "{list:?}");
    assert!(list.contains(&format!("--user-data-dir={}", profile.display())), "{list:?}");
    let child = a["child"].as_u64().unwrap() as u32;
    let id = s.identity.clone().unwrap();

    // 2枚目: 開いている画面の記録がまだ同じプロセスなら、開き直さない
    let again = browser::open_with_prefix(&p, &cfg, "nlm.db-viewer", URL, Some(&id), Some(&py), &[script()], &default);
    assert_eq!(again.identity.as_ref().map(|i| i.pid), Some(id.pid));

    assert!(browser::close(&id, Duration::from_secs(5)));
    assert!(wait(|| !process::alive(id.pid), 10));
    assert!(wait(|| !process::alive(child), 10), "画面の子プロセスが残った");
}

#[test]
fn 閉じてに応じない画面は確かめてから止める() {
    let Some(py) = python() else { return };
    let dir = tempfile::tempdir().unwrap();
    let p = Placement::new(dir.path().join("home"), dir.path().join("local"));
    std::env::set_var("FAKE_BROWSER_IGNORE_CLOSE", "1");
    let s = browser::open_with_prefix(&p, &BrowserConfig::default(), "stubborn", URL, None, Some(&py), &[script()], &|_| true);
    std::env::remove_var("FAKE_BROWSER_IGNORE_CLOSE");
    let profile = p.local.join("browser").join("stubborn");
    assert!(wait(|| args_of(&profile).is_some(), 15));
    let id = s.identity.unwrap();
    assert!(browser::close(&id, Duration::from_secs(1)), "止められない");
    assert!(!process::alive(id.pid));
}

#[test]
fn 番号の合わない記録では触らない() {
    // 自分自身 (試験のプロセス) の番号に、違う起動時刻を付けた記録: 使い回しの場面
    let me = Identity::of(std::process::id()).unwrap();
    let fake = Identity { started: me.started + 12345, ..me.clone() };
    assert!(browser::close(&fake, Duration::from_millis(200)));
    assert!(process::alive(me.pid), "番号だけで別のプロセスを止めた");
}

#[test]
fn chromium_系が無ければ既定のブラウザーへ渡し_閉じられない() {
    let dir = tempfile::tempdir().unwrap();
    let p = Placement::new(dir.path().join("home"), dir.path().join("local"));
    let cfg = BrowserConfig { preferred: vec![], extra_paths: vec![], ..Default::default() };
    let opened = Cell::new(String::new());
    let s = browser::open(&p, &cfg, "x", URL, None, None, &|u| { opened.set(u.to_string()); true });
    assert!(!s.closable);
    assert_eq!(opened.take(), URL);
    assert!(s.note.contains("見つかりません"), "{}", s.note);
    // 設定で既定を選んだときも
    let cfg = BrowserConfig { mode: "default".into(), ..Default::default() };
    let s = browser::open(&p, &cfg, "x", URL, None, None, &|_| true);
    assert!(!s.closable && s.note.contains("設定"));
}

#[test]
fn この端末でない_url_は既定のブラウザーにも渡さない() {
    assert!(!browser::open_with_default_browser("http://example.com/"));
    assert!(!browser::open_with_default_browser("file:///C:/x"));
}
