//! C5: マスタの反映を Python 版と Rust 版で行い、**同じツールの並びになる**か (一時フォルダーだけ)。
//! 行がある場合・行が無い場合・行のツールを変えた場合・マスタからツールを消した場合を順に。
use std::path::{Path, PathBuf};
use std::process::Command;

use launcher::master_write;
use launcher::settings::Settings;
use launcher::sync;
use serde_json::Value;

fn python() -> Option<String> {
    let p = std::env::var("BTL_PYTHON").ok().or_else(|| {
        ["python3", "python"].iter().find(|n| Command::new(n).arg("--version").output().map(|o| o.status.success()).unwrap_or(false)).map(|s| s.to_string())
    });
    if p.is_none() { assert!(std::env::var("CI").is_err(), "CI では Python が要る"); }
    p
}

struct Side { py: String, local: PathBuf, home: PathBuf, master: PathBuf }

impl Side {
    fn run(&self, op: &str) -> Value {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("compat").join("sync_side.py");
        let out = Command::new(&self.py).arg(script).arg(&self.local).arg(&self.home).arg(&self.master).arg(op)
            .env("USERNAME", "user-01").env("COMPUTERNAME", "PC-001").env("PYTHONIOENCODING", "utf-8").output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).unwrap_or(Value::Null)
    }
}

/// 道を、それぞれの一時フォルダーに依らない形にそろえる
fn neutral(v: &Value, root: &Path) -> Value {
    let r = root.to_string_lossy().replace('\\', "\\\\");
    let text = v.to_string().replace(&r, "<root>").replace(&r.to_lowercase(), "<root>").replace(&r.replace("\\\\", "/").to_lowercase(), "<root>");
    serde_json::from_str(&text).unwrap()
}

fn rust_sync(side: &Side) {
    let s = Settings::open(&side.local.join("data").join("launcher.db")).unwrap();
    let r = sync::sync(&s, &side.home, &side.master.to_string_lossy());
    assert!(matches!(r.state, sync::State::Applied | sync::State::NoRow), "{:?}", r.problem);
}

#[test]
fn python_版と同じに反映する() {
    std::env::set_var("USERNAME", "user-01");
    std::env::set_var("COMPUTERNAME", "PC-001");
    let Some(py) = python() else { return };
    let base = tempfile::tempdir().unwrap();
    let a_root = base.path().join("a");
    let b_root = base.path().join("b");
    let mk = |root: &Path| Side { py: py.clone(), local: root.join("local"), home: root.join("home"), master: root.join("share").join("m.sqlite3") };
    let pa = mk(&a_root);
    pa.run("setup");
    let pb = mk(&b_root);
    pb.run("setup");
    // 1. 行がある
    let py1 = neutral(&pa.run("sync"), &a_root);
    rust_sync(&pb);
    let rs1 = neutral(&pb.run("dump"), &b_root);
    assert_eq!(py1, rs1, "行があるとき");
    // 2. 行のツールを変える (Rust のマスタへの書き込みで。Python 側にも同じ書き込み)
    for side in [&pa, &pb] {
        let m = launcher::master::read(&side.master).unwrap();
        let mut pc = m.pcs[0].clone();
        pc.tool_nos = vec![m.tools[1].tool_no];
        let tools: Vec<_> = m.tools.iter().cloned().collect();
        let known: Vec<i64> = tools.iter().map(|t| t.tool_no).collect();
        master_write::write_catalog(&side.master, &tools, &[], &[pc], &[], &known).unwrap();
    }
    let py2 = neutral(&pa.run("sync"), &a_root);
    rust_sync(&pb);
    assert_eq!(py2, neutral(&pb.run("dump"), &b_root), "行のツールを変えたとき");
    // 3. 行を消す (行が無い = この端末にあるマスタのツールを全部)
    for side in [&pa, &pb] {
        let m = launcher::master::read(&side.master).unwrap();
        let known: Vec<i64> = m.tools.iter().map(|t| t.tool_no).collect();
        master_write::write_catalog(&side.master, &m.tools, &[], &[], &[m.pcs[0].pc_no], &known).unwrap();
    }
    let py3 = neutral(&pa.run("sync"), &a_root);
    rust_sync(&pb);
    assert_eq!(py3, neutral(&pb.run("dump"), &b_root), "行が無いとき");
    // 4. マスタからツールを消す
    for side in [&pa, &pb] {
        let m = launcher::master::read(&side.master).unwrap();
        let keep: Vec<_> = m.tools.iter().skip(1).cloned().collect();
        let known: Vec<i64> = m.tools.iter().map(|t| t.tool_no).collect();
        master_write::write_catalog(&side.master, &keep, &[m.tools[0].tool_no], &[], &[], &known).unwrap();
    }
    let py4 = neutral(&pa.run("sync"), &a_root);
    rust_sync(&pb);
    assert_eq!(py4, neutral(&pb.run("dump"), &b_root), "マスタからツールを消したとき");
    assert!(py4["tools"].as_array().unwrap().iter().all(|t| t["app_id"] != "sample.a"), "消したツールは消える: {py4}");
    assert!(py4["tools"].as_array().unwrap().iter().any(|t| t["app_id"] == "local.only"), "この端末だけのツールは残る");
}

#[test]
fn rust_が足した列は_python_の保存で消えない() {
    let Some(_py) = python() else { return };
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("m.sqlite3");
    let t = launcher::master::MasterTool { name: "新方式".into(), start_command: r"C:\t\x.exe".into(), contract: "1".into(), launch_mode: "browser".into(), ..Default::default() };
    master_write::write_catalog(&path, &[t], &[], &[], &[], &[]).unwrap();
    let m = launcher::master::read(&path).unwrap();
    assert_eq!((m.tools[0].contract.as_str(), m.tools[0].launch_mode.as_str()), ("1", "browser"));
}
