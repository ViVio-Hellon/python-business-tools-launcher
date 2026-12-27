//! 動いているツールの記録 (`<ローカル>\runtime\running.json`)。Python 版 `runtime_state.py` と同じ形:
//! `{"format": 1, "tools": {"<app_id>": {app_id, display_name, pid, launch_pid, port, url, health_url, …}}}`。
//!
//! 旧版は知っている項目だけを読む (`_from_dict`) ので、Rust 版が足す項目 (起動時刻など) があっても読める。
//! **記録は手掛かり**。正しさは起動確認 (入口・/api/health) と、PID の起動時刻・実行ファイルで決める。

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::Result;

pub const FORMAT: i64 = 1;

/// 1つの記録 (Python 版 `RunningTool` の項目 ＋ Rust 版の項目)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Running {
    pub app_id: String,
    pub display_name: String,
    pub pid: u32,
    pub launch_pid: u32,
    pub port: i64,
    pub url: String,
    pub health_url: String,
    pub app_root: String,
    pub start_command: String,
    pub work_dir: String,
    pub stop_command: String,
    pub stop_method: String,
    pub browser_pid: u32,
    pub browser_profile: String,
    pub started_at: f64,
    pub ui_mode: String,
    pub confirmed: bool,
    pub by_port: bool,
    // --- Rust 版が足す項目 (旧版は読み飛ばす) ---
    /// `pid` の起動時刻 (同じプロセスかの確かめ。番号の使い回し対策)
    pub pid_started: u64,
    pub pid_exe: String,
    pub launch_started: u64,
    pub launch_exe: String,
    pub browser_started: u64,
    pub browser_exe: String,
    pub contract: String,
    pub mode: String,
}

impl Running {
    fn to_json(&self) -> Value {
        json!({
            "app_id": self.app_id, "display_name": self.display_name, "pid": self.pid,
            "launch_pid": self.launch_pid, "port": self.port, "url": self.url,
            "health_url": self.health_url, "app_root": self.app_root,
            "start_command": self.start_command, "work_dir": self.work_dir,
            "stop_command": self.stop_command,
            "stop_method": if self.stop_method.is_empty() { "auto" } else { &self.stop_method },
            "browser_pid": self.browser_pid, "browser_profile": self.browser_profile,
            "started_at": self.started_at, "owner_pid": std::process::id(),
            "ui_mode": if self.ui_mode.is_empty() { "browser" } else { &self.ui_mode },
            "confirmed": self.confirmed, "by_port": self.by_port,
            "pid_started": self.pid_started, "pid_exe": self.pid_exe,
            "launch_started": self.launch_started, "launch_exe": self.launch_exe,
            "browser_started": self.browser_started, "browser_exe": self.browser_exe,
            "contract": self.contract, "mode": self.mode,
        })
    }

    fn from_json(v: &Map<String, Value>) -> Option<Self> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
        let app_id = s("app_id");
        if app_id.is_empty() {
            return None;
        }
        Some(Self {
            app_id,
            display_name: s("display_name"),
            pid: n("pid") as u32,
            launch_pid: n("launch_pid") as u32,
            port: v.get("port").and_then(Value::as_i64).unwrap_or(0),
            url: s("url"),
            health_url: s("health_url"),
            app_root: s("app_root"),
            start_command: s("start_command"),
            work_dir: s("work_dir"),
            stop_command: s("stop_command"),
            stop_method: s("stop_method"),
            browser_pid: n("browser_pid") as u32,
            browser_profile: s("browser_profile"),
            started_at: v.get("started_at").and_then(Value::as_f64).unwrap_or(0.0),
            ui_mode: s("ui_mode"),
            confirmed: v.get("confirmed").and_then(Value::as_bool).unwrap_or(true),
            by_port: v.get("by_port").and_then(Value::as_bool).unwrap_or(false),
            pid_started: n("pid_started"),
            pid_exe: s("pid_exe"),
            launch_started: n("launch_started"),
            launch_exe: s("launch_exe"),
            browser_started: n("browser_started"),
            browser_exe: s("browser_exe"),
            contract: s("contract"),
            mode: s("mode"),
        })
    }
}

pub fn read_all(path: &Path) -> BTreeMap<String, Running> {
    let mut out = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else { return out };
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&text) else { return out };
    if let Some(Value::Object(tools)) = root.get("tools") {
        for item in tools.values() {
            if let Some(r) = item.as_object().and_then(Running::from_json) {
                out.insert(r.app_id.clone(), r);
            }
        }
    }
    out
}

pub fn write_all(path: &Path, records: &BTreeMap<String, Running>) -> Result<()> {
    if records.is_empty() {
        let _ = std::fs::remove_file(path);
        return Ok(());
    }
    let tools: Map<String, Value> = records.iter().map(|(k, v)| (k.clone(), v.to_json())).collect();
    let data = json!({"format": FORMAT, "tools": tools});
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&temp, serde_json::to_string_pretty(&data)?)?;
    std::fs::rename(&temp, path)?;
    Ok(())
}

pub fn put(path: &Path, running: Running) -> Result<()> {
    let mut all = read_all(path);
    all.insert(running.app_id.clone(), running);
    write_all(path, &all)
}

pub fn remove(path: &Path, app_id: &str) -> Result<()> {
    let mut all = read_all(path);
    if all.remove(app_id).is_some() {
        write_all(path, &all)?;
    }
    Ok(())
}

pub fn now_epoch() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}
