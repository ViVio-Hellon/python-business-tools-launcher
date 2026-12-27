//! 画面の無いランチャーの操作 (段階C の確かめと試験に使う)。
//!
//!   launcher-cli --home <ホーム> [--local <ローカル>] list
//!   launcher-cli --home <ホーム> [--local <ローカル>] check
use std::path::PathBuf;

use launcher::placement::Placement;
use launcher::{distribution, settings::Settings};

fn main() {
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

fn run(p: &Placement, command: &str, _rest: &[String]) -> launcher::Result<()> {
    match command {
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
