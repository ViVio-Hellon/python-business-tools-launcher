//! ツールの入れ替え (zip → 置く → 引き継ぐ → 試しに起動 → この PC だけ切り替え → 戻す → 広げる) を、偽ツールで通す。
//! zip の中の「EXE」は、契約 v1 の偽ツール (contract/fakes/fake_tool.py) を呼ぶ小さな台本 (Linux の試験だけ)。
#![cfg(unix)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use launcher::contract::Mode;
use launcher::master;
use launcher::master::{MasterPc, MasterTool};
use launcher::master_write;
use launcher::placement::Placement;
use launcher::settings::{Contract, Settings, Tool};
use launcher::{fleet, swaps, sync, toolswap};

static ONE: Mutex<()> = Mutex::new(());

struct Env {
    d: tempfile::TempDir,
    p: Placement,
    _g: MutexGuard<'static, ()>,
}

fn env() -> Env {
    let g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    let p = Placement::new(d.path().join("共有 ランチャー"), d.path().join("pc1"));
    p.ensure_local_dirs().unwrap();
    std::env::set_var("FAKE_TOOL_STATE_DIR", d.path().join("state"));
    std::env::set_var("LOCALAPPDATA", d.path().join("appdata"));
    std::env::set_var("BTL_TEST_WEBVIEW2", "yes");
    Env { d, p, _g: g }
}

fn fake(app_id: &str, more: &str) -> Vec<u8> {
    let py = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contract/fakes/fake_tool.py");
    format!("#!/bin/sh\n# --launcher-protocol\nexec python3 '{}' --app-id {app_id} {more} \"$@\"\n", py.display()).into_bytes()
}

fn make_zip(path: &Path, files: &[(&str, &[u8])], sjis: bool) -> PathBuf {
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    for (n, b) in files {
        // 日本語の Windows が作る zip (名前が CP932・印なし) は、ASCII の仮の名前で作って、あとで置き換える
        z.start_file(if sjis { n.replace("配布設定", "@@@@@@@@") } else { n.to_string() }, o).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap();
    if sjis {
        let mut b = std::fs::read(path).unwrap();
        let to: &[u8] = &[0x94, 0x7a, 0x95, 0x7a, 0x90, 0xdd, 0x92, 0xe8];
        while let Some(i) = b.windows(8).position(|w| w == b"@@@@@@@@") { b[i..i + 8].copy_from_slice(to); }
        std::fs::write(path, b).unwrap();
    }
    path.to_path_buf()
}

fn legacy(e: &Env, app_id: &str, name: &str) -> Tool {
    let dir = e.d.path().join("いまの 道具").join(app_id);
    std::fs::create_dir_all(dir.join("config")).unwrap();
    std::fs::write(dir.join("Start.vbs"), "x").unwrap();
    std::fs::write(dir.join("config/settings.json"), r#"{"save_dir": "D:\\out", "version": "0.1"}"#).unwrap();
    Tool { start_command: dir.join("Start.vbs").to_string_lossy().into(), port: 8740, ..Tool::new(app_id, name) }
}

fn snapshot(dir: &Path) -> Vec<(String, u64)> {
    launcher::deploy::build_manifest(dir).unwrap().into_iter().map(|e| (format!("{} {}", e.path, e.sha256), e.size)).collect()
}

#[test]
fn 置く_引き継ぐ_試す_切り替える_戻す() {
    let e = env();
    let s = Settings::open(&e.p.settings_db()).unwrap();
    // 旧版の photo-cleaner は、フォルダーの名前から作った app_id で登録されている
    let old = legacy(&e, "app.photo-cleaner", "写真");
    s.save(&old).unwrap();
    s.save(&legacy(&e, "nlm.db-viewer", "DB")).unwrap();
    std::fs::create_dir_all(e.d.path().join("appdata/PhotoCleaner/data")).unwrap();
    std::fs::create_dir_all(e.d.path().join("appdata/PhotoCleaner/logs")).unwrap();
    std::fs::write(e.d.path().join("appdata/PhotoCleaner/data/a.db"), b"data").unwrap();
    let old_dir = Path::new(&old.start_command).parent().unwrap().to_path_buf();
    std::fs::create_dir_all(old_dir.join("配布設定")).unwrap();
    std::fs::write(old_dir.join("配布設定/共通.json"), b"{}").unwrap();
    let before = snapshot(&old_dir);
    let zip = make_zip(&e.d.path().join("写真 の zip.zip"), &[
        ("道具/PhotoCleaner.exe", &fake("photo-cleaner", "--desktop-only")), ("道具/写真.exe", &fake("photo-cleaner", "--desktop-only")),
        ("道具/config/settings.json", br#"{"save_dir": "", "new_key": 1, "version": "1.2"}"#), ("道具/config/app.json", br#"{"version": "1.2.0"}"#)], false);
    let found = toolswap::inspect(&e.p, &zip).unwrap();
    assert_eq!((found.app_id.as_str(), found.version.as_str(), found.exe_name.as_str()), ("photo-cleaner", "1.2.0", "PhotoCleaner.exe"));
    let base = toolswap::match_registered(&s, &found).unwrap();
    assert_eq!(base.app_id, "app.photo-cleaner");
    let placed = toolswap::place(&e.p, &found).unwrap();
    drop(found);
    assert_eq!(placed.dir, e.p.tool_version_dir("photo-cleaner", "1.2.0"));
    let dirs = toolswap::data_dirs("photo-cleaner", &[&old_dir]);
    let b = toolswap::backup(&e.p, "photo-cleaner", &dirs).unwrap();
    assert!(b.join("1_PhotoCleaner/data/a.db").is_file() && b.join("launcher.db").is_file() && !b.join("1_PhotoCleaner/logs").exists());
    toolswap::carry(&old_dir, &placed, "photo-cleaner", false).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(placed.dir.join("config/settings.json")).unwrap()).unwrap();
    assert_eq!((v["save_dir"].as_str(), v["new_key"].as_i64(), v["version"].as_str()), (Some("D:\\out"), Some(1), Some("1.2")));
    assert!(placed.dir.join("配布設定/共通.json").is_file());
    let pin = toolswap::pin_for(&base, "photo-cleaner", &placed, Mode::Desktop);
    assert_eq!(toolswap::try_start(&e.p, &toolswap::preview(&base, &pin)).unwrap(), "0.1.0-fake");
    let t = swaps::add_pin(&s, &base.app_id, pin).unwrap();
    assert_eq!(launcher::contract::Spec::from_tool(&t).app_id, "photo-cleaner");
    assert_eq!(toolswap::revertible(&s).len(), 1);
    // いまのフォルダーは変わっていない・作業の場所は残っていない
    assert_eq!(snapshot(&old_dir), before);
    assert!(std::fs::read_dir(e.p.shared_tools_dir()).unwrap().flatten().all(|x| !x.file_name().to_string_lossy().starts_with('_')));
    let (_, row) = swaps::pop_pin(&s, &base.app_id, None).unwrap();
    assert_eq!((row.start_command.as_str(), row.port, row.contract), (old.start_command.as_str(), 8740, Contract::Legacy));
}

#[test]
fn 見分けられない_zip_は理由を出して何も残さない() {
    let e = env();
    let s = Settings::open(&e.p.settings_db()).unwrap();
    s.save(&legacy(&e, "nlm.all-tools", "日報")).unwrap();
    let z = |n: &str, f: &[(&str, &[u8])]| make_zip(&e.d.path().join(n), f, false);
    let why = |zip: &Path| toolswap::inspect(&e.p, zip).and_then(|f| toolswap::match_registered(&s, &f).map(|_| ())).unwrap_err();
    assert!(why(&z("a.zip", &[("readme.txt", b"x")])).contains("EXE がありません"));
    assert!(why(&z("b.zip", &[("x.exe", b"MZ old tool")])).contains("新しい方式"));
    assert!(why(&z("c.zip", &[("T.exe", &fake("nlm.all-tools.trial", ""))])).contains("試し"));
    assert!(why(&z("d.zip", &[("T.exe", &fake("nlm.other", ""))])).contains("登録されていません"));
    assert!(why(&z("e.zip", &[("A.exe", &fake("nlm.other", "")), ("B.exe", &fake("nlm.all-tools", ""))])).contains("ちがうツール"));
    assert!(why(&z("f.zip", &[("../x.exe", b"launcher-protocol")])).contains("使えない名前"));
    // 引数の名前が EXE に文字で残らないツールも、環境変数の名前で見分ける
    let only_env = String::from_utf8(fake("nlm.other", "")).unwrap().replace("launcher-protocol", "LAUNCHER_CONTRACT_TEST_BUSY");
    assert!(why(&z("j.zip", &[("T.exe", only_env.as_bytes())])).contains("登録されていません"));
    assert!(why(&z("g.zip", &[("1.zip", b"x"), ("2.zip", b"x")])).contains("2 個"));
    assert!(why(&z("h.zip", &[("launcher.exe", b"launcher-protocol")])).contains("新しい方式"));
    std::fs::write(e.d.path().join("i.zip"), b"broken").unwrap();
    assert!(why(&e.d.path().join("i.zip")).contains("zip として読めません"));
    assert_eq!(std::fs::read_dir(e.p.shared_tools_dir()).unwrap().count(), 0);
}

#[test]
fn zip_の中の_zip_と_日本語の名前と_同じ版の置き直し() {
    let e = env();
    let inner = make_zip(&e.d.path().join("in.zip"), &[("X.exe", &fake("nlm.db-viewer", "")), ("配布設定/a.json", b"{}"), ("config/app.json", br#"{"version":"3.0.0"}"#)], true);
    let outer = make_zip(&e.d.path().join("out.zip"), &[("X.exe", &fake("nlm.db-viewer", "")), ("DBViewer.zip", &std::fs::read(&inner).unwrap())], false);
    let f = toolswap::inspect(&e.p, &outer).unwrap();
    assert_eq!(f.version, "3.0.0");
    let a = toolswap::place(&e.p, &f).unwrap();
    assert!(a.fresh && a.dir.join("配布設定/a.json").is_file());
    let f = toolswap::inspect(&e.p, &inner).unwrap();
    let b = toolswap::place(&e.p, &f).unwrap();
    assert!(!b.fresh && b.dir == a.dir);
    b.undo();
    assert!(a.exe.is_file());
    let other = make_zip(&e.d.path().join("o.zip"), &[("X.exe", &fake("nlm.db-viewer", "--behavior crash")), ("config/app.json", br#"{"version":"3.0.0"}"#)], false);
    let f = toolswap::inspect(&e.p, &other).unwrap();
    let c = toolswap::place(&e.p, &f).unwrap();
    assert_eq!(c.version, "3.0.0-2");
    let pin = toolswap::pin_for(&Tool::new("nlm.db-viewer", "DB"), "nlm.db-viewer", &c, Mode::Browser);
    assert!(toolswap::try_start(&e.p, &toolswap::preview(&Tool::new("nlm.db-viewer", "DB"), &pin)).is_err());
    c.undo();
    assert!(!c.dir.exists() && a.exe.is_file());
}

#[test]
fn この_pc_だけ_広げる_取り消す() {
    let e = env();
    std::env::set_var("USERNAME", "user-01");
    std::env::set_var("COMPUTERNAME", "PC-001");
    let old = legacy(&e, "nlm.db-viewer", "DB");
    let path = e.d.path().join("マスタ.sqlite3");
    master_write::write_catalog(&path, &[MasterTool { name: "DB".into(), start_command: old.start_command.clone(), port: Some(8740), ..Default::default() }], &[], &[MasterPc { enabled: true, tool_nos: vec![-1], ..Default::default() }], &[], &[]).unwrap();
    let text = path.to_string_lossy().into_owned();
    let p2 = Placement::new(&e.p.home, e.d.path().join("pc2"));
    p2.ensure_local_dirs().unwrap();
    let (s1, s2) = (Settings::open(&e.p.settings_db()).unwrap(), Settings::open(&p2.settings_db()).unwrap());
    for s in [&s1, &s2] { s.save(&old).unwrap(); sync::sync(s, &e.p.home, &text); }
    let zip = make_zip(&e.d.path().join("z.zip"), &[("X.exe", &fake("nlm.db-viewer", "")), ("config/app.json", br#"{"version":"3.0.0"}"#)], false);
    let f = toolswap::inspect(&e.p, &zip).unwrap();
    let placed = toolswap::place(&e.p, &f).unwrap();
    let base = toolswap::match_registered(&s1, &f).unwrap();
    swaps::add_pin(&s1, "nlm.db-viewer", toolswap::pin_for(&base, "nlm.db-viewer", &placed, Mode::Desktop)).unwrap();
    let start = |s: &Settings| s.get("nlm.db-viewer").unwrap().unwrap();
    let hash = || std::fs::read(&path).unwrap();
    let before = hash();
    // マスタを何度反映しても、この PC は新しい版のまま。ほかの PC は前の版のまま。マスタは変わらない
    for _ in 0..2 {
        let r = sync::sync(&s1, &e.p.home, &text);
        assert!(!r.changed, "{r:?}");
        sync::sync(&s2, &e.p.home, &text);
        assert_eq!((start(&s1).contract, start(&s2).contract), (Contract::V1, Contract::Legacy));
    }
    assert_eq!(hash(), before);
    // マスタにつながらない・使わないときも、そのまま
    sync::sync(&s1, &e.p.home, "/ない/マスタ.sqlite3");
    sync::sync(&s1, &e.p.home, "");
    assert_eq!(start(&s1).contract, Contract::V1);
    sync::sync(&s1, &e.p.home, &text);
    // 広げる → ほかの PC も次の起動で新しい版。起動ファイルの列は前の版のまま (Python 版のランチャーは変わらない)
    toolswap::spread(&e.p, &s1, &path, "nlm.db-viewer").unwrap();
    let m = master::read(&path).unwrap();
    assert_eq!((m.tools[0].start_command.as_str(), m.tools[0].contract.as_str()), (old.start_command.as_str(), "legacy"));
    for s in [&s1, &s2] { sync::sync(s, &e.p.home, &text); assert_eq!(start(s).start_command, placed.exe.to_string_lossy()); }
    assert!(toolswap::spreadable(&s1).is_empty());
    // 1台だけ前の版に戻す → マスタを反映しても戻ったまま
    let x = swaps::Spread::parse(&m.tools[0].v1).unwrap();
    swaps::pop_pin(&s2, "nlm.db-viewer", Some(&x)).unwrap();
    sync::sync(&s2, &e.p.home, &text);
    assert_eq!((start(&s2).contract, start(&s2).port), (Contract::Legacy, 8740));
    // 設定画面の保存 (全部の列を書く) でも、広げた版は消えない
    master_write::write_catalog(&path, &m.tools, &[], &[], &[], &[1]).unwrap();
    assert_eq!(master::read(&path).unwrap().tools[0].v1, m.tools[0].v1);
    // WebView2 の無い PC ではブラウザ版
    std::env::set_var("BTL_TEST_WEBVIEW2", "none");
    sync::sync(&s1, &e.p.home, &text);
    assert_eq!(start(&s1).launch_mode, "browser");
    std::env::set_var("BTL_TEST_WEBVIEW2", "yes");
    // 取り消す → 全部の PC が前の版
    toolswap::unspread(&e.p, &path, "nlm.db-viewer").unwrap();
    for s in [&s1, &s2] { sync::sync(s, &e.p.home, &text); assert_eq!((start(s).contract, start(s).start_command), (Contract::Legacy, old.start_command.clone())); }
    assert_eq!(s1.get_pc_setting(swaps::KEY).unwrap() + &s2.get_pc_setting(swaps::KEY).unwrap(), "");
    // 広げたあと、ランチャーを起動し直さないまま取り消しても、広げた元の PC だけ残らない
    let base = start(&s1);
    swaps::add_pin(&s1, &base.app_id, toolswap::pin_for(&base, "nlm.db-viewer", &placed, Mode::Desktop)).unwrap();
    toolswap::spread(&e.p, &s1, &path, "nlm.db-viewer").unwrap();
    toolswap::unspread(&e.p, &path, "nlm.db-viewer").unwrap();
    sync::sync(&s1, &e.p.home, &text);
    assert_eq!((start(&s1).contract, start(&s1).start_command), (Contract::Legacy, old.start_command.clone()));
    // この PC で2つの版を続けて試し、広げ、取り消す: この PC も、入れ替える前の版に戻る
    let next = { let zip = make_zip(&e.d.path().join("z2.zip"), &[("X.exe", &fake("nlm.db-viewer", "")), ("config/app.json", br#"{"version":"3.0.1"}"#)], false);
                 toolswap::place(&e.p, &toolswap::inspect(&e.p, &zip).unwrap()).unwrap() };
    let twice = |s: &Settings| for x in [&placed, &next] {
        let base = swaps::base_tools(s).unwrap().into_iter().find(|t| t.app_id == "nlm.db-viewer").unwrap();
        swaps::add_pin(s, "nlm.db-viewer", toolswap::pin_for(&base, "nlm.db-viewer", x, Mode::Desktop)).unwrap();
    };
    twice(&s1);
    toolswap::spread(&e.p, &s1, &path, "nlm.db-viewer").unwrap();
    toolswap::unspread(&e.p, &path, "nlm.db-viewer").unwrap();
    sync::sync(&s1, &e.p.home, &text);
    assert_eq!((start(&s1).contract, start(&s1).start_command), (Contract::Legacy, old.start_command.clone()));
    // 広げたまま、この PC だけ2回戻す: 入れ替える前の版のまま (次の起動で、広げた版に戻らない)
    twice(&s1);
    toolswap::spread(&e.p, &s1, &path, "nlm.db-viewer").unwrap();
    let x = swaps::Spread::parse(&master::read(&path).unwrap().tools[0].v1).unwrap();
    for want in [Contract::V1, Contract::Legacy] {
        swaps::pop_pin(&s1, "nlm.db-viewer", Some(&x)).unwrap();
        sync::sync(&s1, &e.p.home, &text);
        assert_eq!(start(&s1).contract, want);
    }
    let _ = fleet::this_pc();
}
