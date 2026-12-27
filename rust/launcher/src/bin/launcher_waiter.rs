//! launcher-waiter: ランチャー自身の更新の「待ち番」(いまの restart_waiter.py と同じ働き。Python を使わない)。
//!
//!   launcher-waiter --master <マスタの道> --command <起動するコマンド (JSON の配列)>
//!                   [--pid-file <道>] [--every 10] [--hours 24]
//!
//! * ツール管理マスタの「ランチャー更新中」の印 (`__launcher__`) が外れたら、コマンドを起動して終わる (終了コード 0)
//! * 印が外れるまで `--every` 秒ごとに見る (読むだけ)。マスタに届かない間も待ち続ける
//! * `--hours` を過ぎても外れなければ、起動せずに終わる (終了コード 1。利用者が手で起動できる)
//! * 自分の番号を `--pid-file` に書き、終わるとき自分の番号のままなら消す
//! * 待ち番は各 PC のローカルへ写してから動かす (更新の途中の共有フォルダーのファイルを使わない)
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn main() {
    launcher::process::stop_inheriting_std_handles();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let (Some(master), Some(command)) = (value("--master"), value("--command")) else {
        eprintln!("使い方: launcher-waiter --master <道> --command <JSON の配列> [--pid-file <道>] [--every 秒] [--hours 時間]");
        std::process::exit(2);
    };
    let command: Vec<String> = match serde_json::from_str(&command) {
        Ok(c) if !Vec::<String>::is_empty(&c) => c,
        _ => {
            eprintln!("--command は JSON の文字列の配列");
            std::process::exit(2);
        }
    };
    let every = value("--every").and_then(|v| v.parse::<f64>().ok()).unwrap_or(10.0).max(0.05);
    let hours = value("--hours").and_then(|v| v.parse::<f64>().ok()).unwrap_or(24.0);
    let pid_file = value("--pid-file").map(PathBuf::from);
    let me = std::process::id().to_string();
    if let Some(p) = &pid_file {
        let _ = std::fs::write(p, &me);
    }
    let master = PathBuf::from(master);
    let deadline = Instant::now() + Duration::from_secs_f64(hours * 3600.0);
    let mut code = 1;
    while Instant::now() < deadline {
        if launcher::fleet::launcher_marked(&master) == Some(false) {
            let mut cmd = Command::new(&command[0]);
            cmd.args(&command[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            launcher::process::detach(&mut cmd);
            code = if cmd.spawn().is_ok() { 0 } else { 1 };
            break;
        }
        std::thread::sleep(Duration::from_secs_f64(every));
    }
    if let Some(p) = &pid_file {
        if std::fs::read_to_string(p).map(|s| s.trim() == me).unwrap_or(false) {
            let _ = std::fs::remove_file(p);
        }
    }
    std::process::exit(code);
}
