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
    if let Err(message) = launcher_ui::app::run(opts) {
        launcher_ui::app::fatal(&message);
        std::process::exit(1);
    }
}
