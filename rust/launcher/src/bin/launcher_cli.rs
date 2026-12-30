//! 画面の無いランチャーの操作 (段階C の確かめと試験に使う)。
//!
//!   launcher-cli --home <ホーム> [--local <ローカル>] list
//!   launcher-cli --home <ホーム> [--local <ローカル>] check
//!   launcher-cli … start <app_id> [--timeout 秒]   起動して準備が終わるまで待つ (JSON を出す)
//!   launcher-cli … status <app_id>                 起動確認 (JSON)
//!   launcher-cli … stop <app_id> [--force]         止める (JSON)
//!   launcher-cli … adopt                           動いているツールを引き継ぐ (JSON)
use std::path::PathBuf;
use std::time::Duration;

use launcher::placement::Placement;
use launcher::trace::Trace;
use launcher::{distribution, legacy, settings::Settings};
use serde_json::json;

fn main() {
    // 自分の標準入出力を、起こすツールに受け継がせない (Windows)
    launcher::process::stop_inheriting_std_handles();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut take = |flag: &str| -> Option<String> {
        let i = args.iter().position(|a| a == flag)?;
        args.remove(i);
        if i < args.len() { Some(args.remove(i)) } else { None }
    };
    let home = take("--home").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let local = take("--local").map(PathBuf::from);
    let placement = match local {
        Some(l) => Placement::new(home, l),
        None => Placement::from_environment(home),
    };
    let command = args.first().cloned().unwrap_or_else(|| "check".into());
    let code = match run(&placement, &command, &args[1.min(args.len())..]) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    };
    std::process::exit(code);
}

fn trace_for(p: &Placement, s: &Settings) -> Trace {
    let mut dir = s.get_pc_setting("log_dir").unwrap_or_default();
    if dir.trim().is_empty() {
        dir = distribution::load_settings(&p.distribution_settings()).map(|d| d.log_dir).unwrap_or_default();
    }
    Trace::new(&p.logs_dir(), &dir, launcher::VERSION)
}

fn tool(s: &Settings, app_id: Option<&String>) -> launcher::Result<launcher::settings::Tool> {
    let id = app_id.ok_or_else(|| launcher::Error::Invalid("アプリIDを指定してください".into()))?;
    s.get(id)?.ok_or_else(|| launcher::Error::Invalid(format!("登録されていないツールです: {id}")))
}

fn state_name(st: legacy::State) -> &'static str {
    match st {
        legacy::State::Ready => "ready",
        legacy::State::Starting => "starting",
        legacy::State::Stopped => "stopped",
        legacy::State::Other => "other",
        legacy::State::Unknown => "unknown",
    }
}

fn run(p: &Placement, command: &str, rest: &[String]) -> launcher::Result<()> {
    let flag = |name: &str| rest.iter().any(|a| a == name);
    let value = |name: &str| rest.iter().position(|a| a == name).and_then(|i| rest.get(i + 1)).cloned();
    match command {
        "start" => {
            let s = Settings::open(&p.settings_db())?;
            let t = tool(&s, rest.first())?;
            let timeout = value("--timeout").and_then(|v| v.parse().ok()).map(Duration::from_secs).unwrap_or(legacy::START_TIMEOUT);
            let o = launcher::tools::start(p, &trace_for(p, &s), &t, timeout)?;
            println!("{}", json!({"ok": o.ok, "adopted": o.adopted, "pid": o.pid, "url": o.url, "message": o.message, "still_running": o.still_running,
                                  "contract": t.contract.as_str()}));
            if !o.ok { std::process::exit(2); }
        }
        "status" => {
            let s = Settings::open(&p.settings_db())?;
            let t = tool(&s, rest.first())?;
            if t.contract == launcher::settings::Contract::V1 {
                let st = launcher::contract::status(&launcher::contract::Spec::from_tool(&t));
                println!("{}", json!({"state": st.state, "alive": st.usable(), "code": st.code, "url": st.url, "pid": st.pid, "note": st.message}));
            } else {
                let records = launcher::runstate::read_all(&p.running_state());
                let c = legacy::check(&t, records.get(&t.app_id));
                println!("{}", json!({"state": state_name(c.state), "alive": c.alive(), "note": c.note, "url": c.url, "pid": c.pid}));
            }
        }
        "stop" => {
            let s = Settings::open(&p.settings_db())?;
            let t = tool(&s, rest.first())?;
            let o = launcher::tools::stop(p, &trace_for(p, &s), &t, flag("--force"))?;
            println!("{}", json!({"stopped": o.stopped, "refused": o.refused, "failed": o.failed, "message": o.reason,
                                  "method": o.method}));
        }
        "publish" => {
            // publish <版> <写す元のフォルダー>   (--home の共有のホームへ置く)
            let (Some(v), Some(from)) = (rest.first(), rest.get(1)) else { return Err(launcher::Error::Invalid("publish <版> <フォルダー>".into())) };
            let dir = launcher::deploy::publish(&p.home, v, std::path::Path::new(from)).map_err(launcher::Error::Invalid)?;
            println!("{}", json!({"published": v, "dir": dir.display().to_string()}));
        }
        "set-current" => {
            let Some(v) = rest.first() else { return Err(launcher::Error::Invalid("set-current <版|python>".into())) };
            launcher::deploy::set_current(&p.home, v).map_err(launcher::Error::Invalid)?;
            println!("{}", json!({"current": v}));
        }
        "set-setting" => {
            let (Some(k), Some(v)) = (rest.first(), rest.get(1)) else { return Err(launcher::Error::Invalid("set-setting <キー> <値>".into())) };
            Settings::open(&p.settings_db())?.set_pc_setting(k, v)?;
            println!("{}", json!({"set": k}));
        }
        "mark-launcher" => {
            // mark-launcher begin|end <マスタ>
            let (Some(op), Some(m)) = (rest.first(), rest.get(1)) else { return Err(launcher::Error::Invalid("mark-launcher begin|end <マスタ>".into())) };
            let path = std::path::Path::new(m);
            if !path.exists() { launcher::master_write::ensure(path)?; }
            if op == "begin" { launcher::fleet::begin(path, launcher::fleet::LAUNCHER_MARK, "ランチャー", "", "")?; } else { launcher::fleet::end(path, launcher::fleet::LAUNCHER_MARK, "")?; }
            println!("{}", json!({"mark": op}));
        }
        "register" => {
            // register <app_id> <表示名> <起動ファイル> [--contract 1|legacy] [--mode desktop|browser] [--port N]
            let s = Settings::open(&p.settings_db())?;
            let (Some(id), Some(name), Some(start)) = (rest.first(), rest.get(1), rest.get(2)) else {
                return Err(launcher::Error::Invalid("register <app_id> <表示名> <起動ファイル> [--contract 1] [--mode desktop|browser]".into()));
            };
            let mut t = s.get(id)?.unwrap_or_else(|| launcher::settings::Tool::new(id, name));
            t.display_name = name.clone();
            t.start_command = start.clone();
            t.enabled = true;
            if value("--contract").as_deref() == Some("1") {
                t.contract = launcher::settings::Contract::V1;
                t.launch_mode = value("--mode").unwrap_or_else(|| "desktop".into());
                t.port = 0;
            } else {
                t.contract = launcher::settings::Contract::Legacy;
                t.port = value("--port").and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            s.save(&t)?;
            println!("{}", json!({"registered": id, "contract": t.contract.as_str(), "mode": t.launch_mode}));
        }
        "adopt" => {
            let s = Settings::open(&p.settings_db())?;
            let tools = s.all_tools(true)?;
            let found = launcher::tools::adopt(p, &tools)?;
            let list: Vec<_> = found.iter().map(|id| json!({"app_id": id})).collect();
            println!("{}", json!({"adopted": list}));
        }
        "list" => {
            let s = Settings::open_read_only(&p.settings_db())?;
            for t in s.all_tools(true)? {
                println!("{}\t{}\t{}\t{}", t.app_id, t.display_name, t.contract.as_str(), t.start_command);
            }
        }
        "check" => {
            println!("ランチャー (Rust 版) {}", launcher::VERSION);
            println!("ホーム     : {}", p.home.display());
            println!("ローカル   : {}", p.local.display());
            println!("設定DB     : {}", p.settings_db().display());
            println!("パスワード : {:?}", distribution::password_state(&p.password_file()));
            if p.settings_db().exists() {
                let s = Settings::open_read_only(&p.settings_db())?;
                println!("ツール     : {} 件", s.all_tools(true)?.len());
            }
        }
        other => return Err(launcher::Error::Invalid(format!("知らない操作: {other}"))),
    }
    Ok(())
}
