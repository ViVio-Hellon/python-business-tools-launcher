//! 試験用の偽の launcher.exe (Start.vbs の試験で使う。配らない)。
//! 自分の道と引数を、環境変数 BTL_RECORD_ARGS_TO の道へ JSON で書いて終わる。
fn main() {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Ok(to) = std::env::var("BTL_RECORD_ARGS_TO") {
        let text = serde_json::json!({"exe": exe, "args": args}).to_string();
        let _ = std::fs::write(format!("{to}.tmp"), text);
        let _ = std::fs::rename(format!("{to}.tmp"), &to);
    }
}
