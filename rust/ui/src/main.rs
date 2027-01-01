//! 業務ツール統合ランチャー Rust 版 (launcher.exe)。
//!   launcher.exe --home <ホーム> [--local <ローカル>] [--offline]
//!   launcher.exe --trial [--home <いまの共有のランチャーのフォルダー>] [--trial-dir <試しのフォルダー>] [--trial-reset]
//!
//! --trial (実機で試すとき): いまの設定DB・ツール管理マスタ・配布先フォルダを**写して**、写しで動く。
//!   本物は読むだけで、書かない (ロックも、記録も、更新の印も、写しの側に書く)。
//!   いまのランチャー (Python 版) が動いていれば、起動しない (同じ PC で同時に動かさない)。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

fn main() {
    launcher::process::stop_inheriting_std_handles();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_default();
    let opts = launcher_ui::app::Options {
        home: value("--home").map(PathBuf::from),
        local: value("--local").map(PathBuf::from),
        offline: flag("--offline"),
        trial: flag("--trial"),
        trial_dir: value("--trial-dir").map(PathBuf::from),
        trial_reset: flag("--trial-reset"),
        exe_dir,
    };
    if flag("--place-on-share") {
        let quiet = flag("--quiet");
        launcher_ui::app::QUIET.store(quiet, std::sync::atomic::Ordering::Relaxed);
        let from = value("--from").map(PathBuf::from).unwrap_or_else(|| opts.exe_dir.clone());
        let r = launcher_ui::app::place_on_share(&opts, &from);
        let (m, code) = match r { Ok(m) => (m, 0), Err(m) => (m, 1) };
        let _ = std::fs::write(opts.exe_dir.join("共有に置く_結果.txt"), &m);
        if !quiet { launcher_ui::native::message_box(launcher_ui::app::NAME, &m, false); }
        std::process::exit(code);
    }
    if flag("--switch-this-pc") || flag("--switch-back") {
        let quiet = flag("--quiet");
        launcher_ui::app::QUIET.store(quiet, std::sync::atomic::Ordering::Relaxed);
        match launcher_ui::app::switch_this_pc(&opts, flag("--switch-back")) {
            Ok(m) => { if !quiet { launcher_ui::native::message_box(launcher_ui::app::NAME, &m, false); } }
            Err(m) => {
                // 知らせを出さないとき (試験) も、理由をファイルに残す
                let local = opts.local.clone().unwrap_or_else(launcher::placement::default_local_root);
                let _ = std::fs::create_dir_all(local.join("logs"));
                let _ = std::fs::write(local.join("logs").join("switch_error.txt"), &m);
                if !quiet { launcher_ui::native::message_box(launcher_ui::app::NAME, &m, false); }
                std::process::exit(1);
            }
        }
        return;
    }
    // ツールの入れ替え・戻し・広げる (bat から)。答えはいつも <ローカル>\logs\tool_swap_result.txt にも残す
    if let Some(action) = launcher_ui::swap_ui::ACTIONS.iter().find(|a| flag(a)) {
        let quiet = flag("--quiet");
        launcher_ui::app::QUIET.store(quiet, std::sync::atomic::Ordering::Relaxed);
        // 引数の名前と、その値を除いた残り = bat に重ねた (または渡した) ファイル
        let mut files = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if ["--home", "--local", "--choose"].contains(&a.as_str()) { it.next(); } else if !a.starts_with("--") { files.push(PathBuf::from(a)); }
        }
        let r = launcher_ui::swap_ui::run(&opts, action, &files, value("--choose").as_deref());
        let (m, code) = match r { Ok(m) => (m, 0), Err(m) => (m, 1) };
        let local = opts.local.clone().unwrap_or_else(launcher::placement::default_local_root);
        let _ = std::fs::create_dir_all(local.join("logs"));
        let _ = std::fs::write(local.join("logs").join("tool_swap_result.txt"), &m);
        if !quiet { launcher_ui::native::message_box(launcher_ui::app::NAME, &m, false); }
        std::process::exit(code);
    }
    if let Err(message) = launcher_ui::app::run(opts) {
        launcher_ui::app::fatal(&message);
        std::process::exit(1);
    }
}
