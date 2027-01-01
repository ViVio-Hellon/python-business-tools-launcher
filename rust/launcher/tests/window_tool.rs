//! 確かめる口 (入口・health) の無い窓のツール。起動ファイルはツールを起こしてすぐ終わるので、フォルダーから起動した
//! プロセスで見る。Windows では本物と同じ形 (Start.vbs → pythonw の tkinter の窓)、Linux では sh → python3。
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use launcher::legacy;
use launcher::placement::Placement;
use launcher::process;
use launcher::runstate;
use launcher::settings::{Settings, Tool};
use launcher::trace::Trace;

const PY: &str = if cfg!(windows) { "pythonw" } else { "python3" };

struct Env { _d: tempfile::TempDir, p: Placement, t: Trace, folder: PathBuf }

fn env(name: &str) -> Env {
    let d = tempfile::tempdir().unwrap();
    let p = Placement::new(d.path().join("共有 ランチャー"), d.path().join("pc1"));
    p.ensure_local_dirs().unwrap();
    let folder = d.path().join("道具").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("main.py"), if cfg!(windows) { "import tkinter\nw = tkinter.Tk()\nw.title('test tool')\nw.mainloop()\n" } else { "import time\ntime.sleep(60)\n" }).unwrap();
    let t = Trace::new(&p.logs_dir(), "", "test");
    Env { p, t, folder, _d: d }
}

fn entry(folder: &Path) -> String {
    let f = if cfg!(windows) { folder.join("Start.vbs") } else { folder.join("start.sh") };
    let text = if cfg!(windows) {
        "Set s = CreateObject(\"WScript.Shell\")\r\nh = CreateObject(\"Scripting.FileSystemObject\").GetParentFolderName(WScript.ScriptFullName)\r\ns.Run \"pythonw \" & Chr(34) & h & \"\\main.py\" & Chr(34), 0, False\r\n".to_string()
    } else {
        "#!/bin/sh\npython3 \"$(dirname \"$0\")/main.py\" >/dev/null 2>&1 &\n".to_string()
    };
    std::fs::write(&f, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    f.to_string_lossy().into_owned()
}

fn tool(e: &Env, id: &str) -> Tool {
    Tool { start_command: entry(&e.folder), ui_mode: "app".into(), stop_method: "auto".into(), ..Tool::new(id, id) }
}

fn by_hand(folder: &Path) -> Child {
    Command::new(PY).arg(folder.join("main.py")).spawn().unwrap()
}

fn until(mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(20) {
        if f() { return true; }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

#[test]
fn 起動ファイルがすぐ終わる窓のツールを起動して止める() {
    let e = env("a");
    let s = Settings::open(&e.p.settings_db()).unwrap();
    let t = tool(&e, "app.a");
    s.save(&t).unwrap();
    let o = legacy::start(&e.p, &e.t, &t, Duration::from_secs(40)).unwrap();
    assert!(o.ok && !o.adopted && process::alive(o.pid), "{o:?}");
    let rec = runstate::read_all(&e.p.running_state());
    assert!(legacy::check(&t, rec.get("app.a")).alive(), "起動ファイルが終わったあとも、動いていると分かる");
    // もう一度起動しても、2つ目を起こさない
    let again = legacy::start(&e.p, &e.t, &t, Duration::from_secs(40)).unwrap();
    assert!(again.ok && again.adopted && again.pid == o.pid, "{again:?}");
    let r = legacy::stop(&e.p, &e.t, &t, false).unwrap();
    assert!(r.stopped && until(|| !process::alive(o.pid)), "{r:?}");
}

#[test]
fn 記録が無くても_窓のツールを引き継いで止められる() {
    let e = env("b");
    let s = Settings::open(&e.p.settings_db()).unwrap();
    let t = tool(&e, "app.b");
    s.save(&t).unwrap();
    assert!(legacy::adopt(&e.p, std::slice::from_ref(&t)).unwrap().is_empty());
    let mut c = by_hand(&e.folder);
    assert!(until(|| legacy::running(&e.p, &t, None).alive()));
    assert_eq!(legacy::adopt(&e.p, std::slice::from_ref(&t)).unwrap().len(), 1);
    let r = legacy::stop(&e.p, &e.t, &t, false).unwrap();
    assert!(r.stopped, "{r:?}");
    c.wait().unwrap();
}

#[test]
fn フォルダーがほかのツールと重なるときは_フォルダーで見分けない() {
    let e = env("c");
    let s = Settings::open(&e.p.settings_db()).unwrap();
    let t = tool(&e, "app.c");
    s.save(&t).unwrap();
    s.save(&Tool { start_command: e.folder.join("中").join("start.bat").to_string_lossy().into_owned(), ..Tool::new("app.inner", "中のツール") }).unwrap();
    let mut c = by_hand(&e.folder);
    std::thread::sleep(Duration::from_secs(3));
    assert!(!legacy::running(&e.p, &t, None).alive());
    let r = legacy::stop(&e.p, &e.t, &t, false).unwrap();
    assert!(r.stopped && r.method == "none" && c.try_wait().unwrap().is_none(), "無関係かもしれないものは止めない: {r:?}");
    c.kill().unwrap();
    c.wait().unwrap();
}

/// `/api/health` の無い Web のツールは、そのツールのプロセスがポートで待ち受けているかで見る。ほかのアプリが同じポートに居ても取り違えない
#[test]
fn 起動確認の無いツールを_ポートの持ち主で見る() {
    let e = env("e");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    std::fs::write(e.folder.join("main.py"), format!("import http.server\nhttp.server.HTTPServer(('127.0.0.1', {port}), http.server.SimpleHTTPRequestHandler).serve_forever()\n")).unwrap();
    let s = Settings::open(&e.p.settings_db()).unwrap();
    let t = Tool { port: port.into(), ui_mode: String::new(), ..tool(&e, "app.e") };
    s.save(&t).unwrap();
    let other = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    assert!(!legacy::check(&t, None).alive(), "ほかのアプリのポート");
    drop(other);
    let o = legacy::start(&e.p, &e.t, &t, Duration::from_secs(40)).unwrap();
    assert!(o.ok && o.url.contains(&port.to_string()), "{o:?}");
    assert!(runstate::read_all(&e.p.running_state())["app.e"].by_port);
    let r = legacy::stop(&e.p, &e.t, &t, false).unwrap();
    assert!(r.stopped && until(|| !process::alive(o.pid)), "{r:?}");
}

/// Start.vbs が窓の版を起こすツール: ポートの設定はあるが応答しない。自分の窓を出したら「起動した」
#[cfg(windows)]
#[test]
fn 応答が無くても_自分の窓を出したら起動とみなす() {
    let e = env("f");
    std::fs::create_dir_all(e.folder.join("config")).unwrap();
    std::fs::write(e.folder.join("config").join("app.json"), "{\"app_id\": \"app.f\"}").unwrap();
    let s = Settings::open(&e.p.settings_db()).unwrap();
    let t = Tool { port: 49999, ui_mode: String::new(), ..tool(&e, "app.f") };
    s.save(&t).unwrap();
    let o = legacy::start(&e.p, &e.t, &t, Duration::from_secs(40)).unwrap();
    assert!(o.ok && o.url.is_empty(), "画面はツールの窓。ブラウザーは開かない: {o:?}");
    let a = legacy::adopt(&e.p, std::slice::from_ref(&t)).unwrap();
    assert!(a.len() == 1 && runstate::read_all(&e.p.running_state())["app.f"].url.is_empty());
    let r = legacy::stop(&e.p, &e.t, &t, false).unwrap();
    assert!(r.stopped && r.method == "close_window", "{r:?}");
}

/// ツールが開いた利用者のブラウザー (フォルダーの外の実行ファイル) は、ツールを止めても残る
#[test]
fn ツールが開いた外のアプリは_ツールを止めても残る() {
    let e = env("g");
    let (list, note) = if cfg!(windows) { ("['ping', '-n', '60', '127.0.0.1']", "creationflags=8") } else { ("['sleep', '60']", "") };
    let out = e.folder.join("child.txt");
    std::fs::write(e.folder.join("main.py"), format!("import subprocess, time, pathlib\nc = subprocess.Popen({list}, {note})\npathlib.Path(r'{}').write_text(str(c.pid))\ntime.sleep(60)\n", out.display())).unwrap();
    let s = Settings::open(&e.p.settings_db()).unwrap();
    let t = tool(&e, "app.g");
    s.save(&t).unwrap();
    let o = legacy::start(&e.p, &e.t, &t, Duration::from_secs(40)).unwrap();
    assert!(o.ok, "{o:?}");
    let child = process::Identity::of(std::fs::read_to_string(&out).unwrap().trim().parse().unwrap()).unwrap();
    let r = legacy::stop(&e.p, &e.t, &t, true).unwrap();
    assert!(r.stopped && until(|| !process::alive(o.pid)), "{r:?}");
    assert!(child.still_same(), "ツールの外のアプリは止めない");
    process::terminate_verified(&child);
}

#[test]
fn 広すぎるフォルダーは使わない() {
    let wide: &[&str] = if cfg!(windows) { &["C:\\", "C:\\Windows", "C:\\Program Files", "D:\\tools"] } else { &["/", "/usr", "/usr/bin", "/usr/local/bin"] };
    for w in wide { assert!(!process::folder_is_specific(Path::new(w)), "{w}"); }
    assert!(process::folder_is_specific(Path::new(r"\\server-01\share\tools\a")));
}

/// 起動ファイルが「見つかりません」の窓を出しているだけのときは、起動したとは言わない
#[cfg(windows)]
#[test]
fn 起動ファイルのエラーの窓は_ツールの窓と数えない() {
    let e = env("d");
    let s = Settings::open(&e.p.settings_db()).unwrap();
    let t = tool(&e, "app.d");
    std::fs::write(&t.start_command, "MsgBox \"not found\", 16, \"test\"\r\n").unwrap();
    s.save(&t).unwrap();
    let o = legacy::start(&e.p, &e.t, &t, Duration::from_secs(15)).unwrap();
    assert!(!o.ok, "{o:?}");
}
