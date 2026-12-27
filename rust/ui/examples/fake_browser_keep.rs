//! 試験用の偽ブラウザー (配らない)。受け取った引数を BTL_FAKE_BROWSER_LOG の道へ1行ずつ足し、閉じられるまで動き続ける。
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Ok(log) = std::env::var("BTL_FAKE_BROWSER_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
            let _ = writeln!(f, "{} {}", std::process::id(), args.join(" "));
        }
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}
