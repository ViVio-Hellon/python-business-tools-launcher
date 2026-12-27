//! ランチャー自身の多重起動防止。Python 版 `launch_guard.py` と**同じファイル・同じ形**
//! (`<ローカル>\runtime\launcher.lock` の JSON: app_id・pid・started_at・python・app_root)。
//! 新旧のランチャーが同じロックで止め合う (同じ PC で同時に動かさない)。
//!
//! * 作成と占有を1回で行う (無ければ作る、あれば失敗する)
//! * 残っていたロックは、その番号のプロセスが**ロックより前から**動いているかで本人か決める
//!   (番号の使い回しで起動できなくならない)

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::process::Identity;

pub const APP_ID: &str = "nlm.business-tools-launcher";

#[derive(Debug, Clone, PartialEq)]
pub struct LockInfo {
    pub app_id: String,
    pub pid: u32,
    pub started_at: f64,
    pub python: String,
    pub app_root: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// 取れた
    Acquired,
    /// ほかのランチャーが動いている (その中身)
    Running(LockInfo),
}

pub fn read(path: &Path) -> Option<LockInfo> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    Some(LockInfo {
        app_id: v.get("app_id")?.as_str()?.to_string(),
        pid: v.get("pid")?.as_u64()? as u32,
        started_at: v.get("started_at").and_then(Value::as_f64).unwrap_or(0.0),
        python: v.get("python").and_then(Value::as_str).unwrap_or("").to_string(),
        app_root: v.get("app_root").and_then(Value::as_str).unwrap_or("").to_string(),
    })
}

/// そのロックの持ち主が、いま動いているか (番号が同じで、ロックより前から動いている)
pub fn holder_alive(info: &LockInfo) -> bool {
    let Some(id) = Identity::of(info.pid) else { return false };
    if info.pid == std::process::id() {
        return false;
    }
    // id.started は 100ns (Windows FILETIME) か秒 (ほか)。秒にそろえて比べる
    let started = crate::process::started_epoch(&id);
    match started {
        Some(s) => s <= info.started_at + 2.0,
        None => true,
    }
}

fn write_new(path: &Path, home: &Path) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    let info = serde_json::json!({
        "app_id": APP_ID,
        "pid": std::process::id(),
        "started_at": crate::runstate::now_epoch(),
        "python": std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        "app_root": home.to_string_lossy(),
    });
    f.write_all(serde_json::to_string_pretty(&info).unwrap().as_bytes())
}

/// ロックを取る
pub fn acquire(path: &Path, home: &Path) -> Verdict {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    for _ in 0..2 {
        match write_new(path, home) {
            Ok(()) => return Verdict::Acquired,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                match read(path) {
                    Some(info) if holder_alive(&info) => return Verdict::Running(info),
                    _ => {
                        // 残っていたロック (電源断など)。消して取り直す
                        let _ = std::fs::remove_file(path);
                    }
                }
            }
            // 作れない (権限など): 起動を止めない
            Err(_) => return Verdict::Acquired,
        }
    }
    Verdict::Acquired
}

/// 自分のロックなら消す
pub fn release(path: &Path) {
    if read(path).map(|i| i.pid == std::process::id()).unwrap_or(false) {
        let _ = std::fs::remove_file(path);
    }
}

/// 試しの起動で、本物のロック (読むだけ) を見て、ランチャーが動いていないか
pub fn real_launcher_running(real_lock: &PathBuf) -> Option<LockInfo> {
    read(real_lock).filter(holder_alive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn 取る_止め合う_残りを片付ける() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("runtime").join("launcher.lock");
        assert_eq!(acquire(&p, d.path()), Verdict::Acquired);
        let info = read(&p).unwrap();
        assert_eq!((info.app_id.as_str(), info.pid), (APP_ID, std::process::id()));
        // ほかのランチャー (いまより前から動いているプロセス = 親) が持っているロック
        let parent = std::os::unix::process::parent_id();
        std::fs::write(&p, format!(r#"{{"app_id":"{APP_ID}","pid":{parent},"started_at":{}}}"#, crate::runstate::now_epoch())).unwrap();
        assert!(matches!(acquire(&p, d.path()), Verdict::Running(_)));
        // 番号の使い回し: ロックより後に起動したプロセス (ロックの時刻を大昔にする)
        std::fs::write(&p, format!(r#"{{"app_id":"{APP_ID}","pid":{parent},"started_at":1.0}}"#)).unwrap();
        assert_eq!(acquire(&p, d.path()), Verdict::Acquired);
        release(&p);
        assert!(!p.exists());
    }
}
