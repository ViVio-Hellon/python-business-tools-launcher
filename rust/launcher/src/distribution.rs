//! 配布先フォルダ (`<ホーム>\distribution`) と管理者パスワード。
//!
//! Python 版 `launcher/distribution.py` と同じファイル・同じ形:
//! * `settings.json`: `{"format": 1, "tools": [...], "bar": {"position_idle", "position_active"},
//!   "logs": {"dir"}, "tool_master": {"path"}}`。
//!   知らない項目は読み飛ばす (旧版もそうしている)
//! * `password.json`: `{"format": 1, "algorithm": "pbkdf2_sha256", "iterations": 200000, "salt": hex, "hash": hex}`。
//!   無ければ既定のパスワード。**壊れていれば常に不一致** (既定に戻さない)

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{Error, Result};

pub const FORMAT: i64 = 1;
pub const ALGORITHM: &str = "pbkdf2_sha256";
pub const ITERATIONS: u32 = 200_000;
pub const MIN_PASSWORD_LENGTH: usize = 4;
/// 既定のパスワード (Python 版と同じ。C0-3: 既定のまま使っていれば変更を促す)
pub const DEFAULT_PASSWORD: &str = "nisk";

/// 配布先フォルダのツール1件。書かれていない項目は `None` (触らない)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DistItem {
    pub app_id: String,
    pub display_name: Option<String>,
    pub order_no: Option<i64>,
    pub repository: Option<String>,
    pub start_command: Option<String>,
    pub start_args: Option<String>,
    pub port: Option<i64>,
    pub health_path: Option<String>,
    pub stop_method: Option<String>,
    pub enabled: Option<bool>,
    pub ui_mode: Option<String>,
}

impl DistItem {
    fn from_json(map: &serde_json::Map<String, Value>) -> Self {
        let text = |k: &str| map.get(k).and_then(Value::as_str).map(|s| s.trim().to_string());
        // Python 版 `_tool_values`: 整数は bool を除く
        let int = |k: &str| match map.get(k) {
            Some(Value::Number(n)) => n.as_i64(),
            _ => None,
        };
        Self {
            app_id: text("app_id").unwrap_or_default(),
            display_name: text("display_name"),
            order_no: int("order_no"),
            repository: text("repository"),
            start_command: map.get("start_command").and_then(Value::as_str).map(str::to_string),
            start_args: text("start_args"),
            port: int("port"),
            health_path: text("health_path"),
            stop_method: map.get("stop_method").and_then(Value::as_str).map(str::to_string),
            enabled: map.get("enabled").and_then(Value::as_bool),
            ui_mode: map.get("ui_mode").and_then(Value::as_str).map(str::to_string),
        }
    }
}

/// `settings.json` の中身
#[derive(Debug, Clone, Default)]
pub struct DistSettings {
    pub tools: Vec<DistItem>,
    /// 使えなかった項目 (アプリIDが無い・空白入り)
    pub rejected: Vec<String>,
    pub bar_position_idle: String,
    pub bar_position_active: String,
    pub log_dir: String,
    pub tool_master: String,
}

/// `settings.json` を読む。無ければ空。壊れていればエラー (理由つき)
pub fn load_settings(path: &Path) -> Result<DistSettings> {
    if !path.exists() {
        return Ok(DistSettings::default());
    }
    let text = std::fs::read_to_string(path)?;
    let text = text.trim_start_matches('\u{feff}');
    let data: Value = serde_json::from_str(text)
        .map_err(|e| Error::Invalid(format!("配布先フォルダの settings.json を読めません: {e}")))?;
    let Some(obj) = data.as_object() else {
        return Err(Error::Invalid("settings.json の中身が { } ではありません".into()));
    };
    let mut unique: BTreeMap<String, (usize, serde_json::Map<String, Value>)> = BTreeMap::new();
    let mut rejected = Vec::new();
    if let Some(Value::Array(items)) = obj.get("tools") {
        for (index, item) in items.iter().enumerate() {
            let usable = item
                .as_object()
                .and_then(|m| m.get("app_id"))
                .map(|v| value_text(v).trim().to_string())
                .filter(|id| !id.is_empty() && !id.chars().any(char::is_whitespace));
            match (item.as_object(), usable) {
                (Some(map), Some(app_id)) => {
                    // 同じアプリIDが2度あれば1つにまとめる (後に書かれた項目が勝つ)
                    let entry = unique.entry(app_id.clone()).or_insert((index, serde_json::Map::new()));
                    for (k, v) in map {
                        entry.1.insert(k.clone(), v.clone());
                    }
                    entry.1.insert("app_id".into(), Value::String(app_id));
                }
                _ => rejected.push(item.get("app_id").map(value_text).unwrap_or_else(|| item.to_string())),
            }
        }
    }
    let mut ordered: Vec<(usize, serde_json::Map<String, Value>)> = unique.into_values().collect();
    ordered.sort_by_key(|(i, _)| *i);
    // Python 版 `_bar_setting`・`log_dir`・`tool_master`: 入れ物の中の文字だけを読む
    let inner = |outer: &str, key: &str| -> String {
        obj.get(outer)
            .and_then(Value::as_object)
            .and_then(|m| m.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    Ok(DistSettings {
        tools: ordered.iter().map(|(_, m)| DistItem::from_json(m)).collect(),
        rejected,
        bar_position_idle: inner("bar", "position_idle"),
        bar_position_active: inner("bar", "position_active"),
        log_dir: inner("logs", "dir"),
        tool_master: inner("tool_master", "path"),
    })
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// 管理者パスワード
// ---------------------------------------------------------------------------

/// パスワードのファイルの状態
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasswordState {
    /// `password.json` が無い: 既定のパスワード (C0-3: 変更を促す)
    Default,
    /// 変えてある
    Custom,
    /// 壊れている: 確かめようがないので常に不一致
    Broken(String),
}

pub fn password_state(path: &Path) -> PasswordState {
    match read_password(path) {
        Ok(None) => PasswordState::Default,
        Ok(Some(_)) => PasswordState::Custom,
        Err(e) => PasswordState::Broken(e.to_string()),
    }
}

struct PasswordRecord {
    salt: Vec<u8>,
    hash: Vec<u8>,
    iterations: u32,
}

fn read_password(path: &Path) -> Result<Option<PasswordRecord>> {
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(path)?;
    let data: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| Error::Invalid(format!("password.json を読めません: {e}")))?;
    let obj = data.as_object().ok_or_else(|| Error::Invalid("password.json の中身が { } ではありません".into()))?;
    if obj.get("algorithm").and_then(Value::as_str) != Some(ALGORITHM) {
        return Err(Error::Invalid("password.json の algorithm が違います".into()));
    }
    let hex_of = |k: &str| -> Result<Vec<u8>> {
        let s = obj.get(k).and_then(Value::as_str).ok_or_else(|| Error::Invalid(format!("password.json に {k} がありません")))?;
        hex::decode(s).map_err(|_| Error::Invalid(format!("password.json の {k} が16進ではありません")))
    };
    let iterations = obj
        .get("iterations")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0 && *n <= u32::MAX as u64)
        .ok_or_else(|| Error::Invalid("password.json の iterations が数ではありません".into()))? as u32;
    Ok(Some(PasswordRecord { salt: hex_of("salt")?, hash: hex_of("hash")?, iterations }))
}

/// 合っているか。`password.json` が無ければ既定のパスワードと比べる。壊れていれば常に偽
pub fn verify_password(path: &Path, text: &str) -> bool {
    match read_password(path) {
        Ok(None) => constant_time_eq(text.as_bytes(), DEFAULT_PASSWORD.as_bytes()),
        Ok(Some(record)) => {
            let actual = pbkdf2_sha256(text.as_bytes(), &record.salt, record.iterations, record.hash.len().max(1));
            constant_time_eq(&actual, &record.hash)
        }
        Err(_) => false,
    }
}

/// 既定のパスワードのまま使っているか (C0-3: 変更を促す表示に使う)
pub fn is_default_password_in_use(path: &Path, entered: &str) -> bool {
    password_state(path) == PasswordState::Default || entered == DEFAULT_PASSWORD
}

pub fn validate_new_password(text: &str) -> Result<()> {
    if text.chars().count() < MIN_PASSWORD_LENGTH {
        return Err(Error::Invalid(format!("{MIN_PASSWORD_LENGTH}文字以上にしてください")));
    }
    if text.trim() != text {
        return Err(Error::Invalid("前後に空白を入れないでください".into()));
    }
    Ok(())
}

/// パスワードを決める (変える)。Python 版と同じ形で書く (置き換えで書くので、読む側が半端を読まない)
pub fn set_password(path: &Path, text: &str) -> Result<()> {
    validate_new_password(text)?;
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| Error::Invalid(format!("乱数を取れません: {e}")))?;
    let hash = pbkdf2_sha256(text.as_bytes(), &salt, ITERATIONS, 32);
    let record = serde_json::json!({
        "format": FORMAT,
        "algorithm": ALGORITHM,
        "iterations": ITERATIONS,
        "salt": hex::encode(salt),
        "hash": hex::encode(hash),
    });
    crate::write_atomic(path, serde_json::to_string_pretty(&record)?.as_bytes())
}

// --- PBKDF2-HMAC-SHA256 (Python の hashlib.pbkdf2_hmac('sha256', …) と同じ結果) -------------
fn hmac_sha256(key: &[u8], data: &[&[u8]]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    for part in data {
        inner.update(part);
    }
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner);
    outer.finalize().into()
}

pub fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32, length: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(length);
    let mut block: u32 = 1;
    while out.len() < length {
        let mut u = hmac_sha256(password, &[salt, &block.to_be_bytes()]);
        let mut t = u;
        for _ in 1..iterations {
            u = hmac_sha256(password, &[&u]);
            for (a, b) in t.iter_mut().zip(u.iter()) {
                *a ^= b;
            }
        }
        let take = (length - out.len()).min(32);
        out.extend_from_slice(&t[..take]);
        block += 1;
    }
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbkdf2_は既知の値と一致する() {
        // RFC 7914 §11 の PBKDF2-HMAC-SHA256 の試験値
        let out = pbkdf2_sha256(b"passwd", b"salt", 1, 64);
        assert_eq!(
            hex::encode(out),
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc\
             49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783"
        );
    }

    #[test]
    fn パスワードの無いときは既定_壊れていれば常に不一致() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("password.json");
        assert_eq!(password_state(&path), PasswordState::Default);
        assert!(verify_password(&path, DEFAULT_PASSWORD));
        assert!(!verify_password(&path, "違う"));
        std::fs::write(&path, "{壊れた").unwrap();
        assert!(matches!(password_state(&path), PasswordState::Broken(_)));
        assert!(!verify_password(&path, DEFAULT_PASSWORD), "壊れていても既定に戻さない");
    }

    #[test]
    fn 変えたパスワードを確かめられる() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("password.json");
        set_password(&path, "abcd1234").unwrap();
        assert_eq!(password_state(&path), PasswordState::Custom);
        assert!(verify_password(&path, "abcd1234"));
        assert!(!verify_password(&path, DEFAULT_PASSWORD));
        assert!(set_password(&path, "abc").is_err());
    }
}

/// 配布先フォルダの settings.json を読み、［設定］に出す1行 (Python 版 state_text と同じ)
pub fn state_text(path: &Path) -> String {
    let raw = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok());
    let Some(v) = raw else {
        return if path.exists() { "設定を読めません (起動時の案内を見てください)".into() } else { "まだ作っていません".into() };
    };
    let n = v.get("tools").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
    if n == 0 {
        return "まだ作っていません".into();
    }
    let made = v.get("generated_at").and_then(Value::as_str).unwrap_or("");
    let on = v.get("generated_on").and_then(Value::as_str).unwrap_or("");
    let mut t = format!("{n}件");
    if !made.is_empty() {
        t += &format!(" / {made}");
        if !on.is_empty() {
            t += &format!(" に {on} で作成");
        }
    }
    t
}

/// ランチャーのフォルダーを起点にした相対パス (区切りは /)。相対にできなければ絶対のまま
pub fn to_relative(start_command: &str, home: &Path) -> String {
    let text = start_command.trim().trim_matches('"');
    if text.is_empty() {
        return String::new();
    }
    let norm = |s: &str| s.replace('\\', "/");
    let full = norm(text);
    let root = norm(&home.to_string_lossy());
    let fl: Vec<&str> = full.split('/').filter(|s| !s.is_empty()).collect();
    let rl: Vec<&str> = root.split('/').filter(|s| !s.is_empty()).collect();
    if fl.is_empty() || rl.is_empty() || !fl[0].eq_ignore_ascii_case(rl[0]) || full.starts_with("//") != root.starts_with("//") {
        return full;
    }
    let common = fl.iter().zip(rl.iter()).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
    let mut parts: Vec<String> = std::iter::repeat("..".to_string()).take(rl.len() - common).collect();
    parts.extend(fl[common..].iter().map(|s| s.to_string()));
    parts.join("/")
}

/// 端末の設定から配布先フォルダの settings.json を作る (作り直す)。パスワードには触らない
pub fn export_tools(path: &Path, tools: &[crate::settings::Tool], home: &Path, launcher_version: &str,
                    bar_idle: &str, bar_active: &str, log_dir: &str, tool_master: &str) -> Result<()> {
    let items: Vec<Value> = tools.iter().map(|t| serde_json::json!({
        "app_id": t.app_id, "display_name": t.display_name, "order_no": t.order_no, "repository": t.repository,
        "start_command": to_relative(&t.start_command, home), "start_args": t.start_args, "port": t.port,
        "health_path": t.health_path, "stop_method": t.stop_method, "enabled": t.enabled, "ui_mode": t.ui_mode,
    })).collect();
    let mut data = serde_json::json!({
        "format": 1,
        "generated_at": chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        "generated_on": crate::trace::computer_name(),
        "launcher_version": launcher_version,
        "tools": items,
    });
    let mut bar = serde_json::Map::new();
    if !bar_idle.is_empty() { bar.insert("position_idle".into(), bar_idle.into()); }
    if !bar_active.is_empty() { bar.insert("position_active".into(), bar_active.into()); }
    if !bar.is_empty() { data["bar"] = Value::Object(bar); }
    if !log_dir.is_empty() { data["logs"] = serde_json::json!({"dir": log_dir}); }
    if !tool_master.is_empty() { data["tool_master"] = serde_json::json!({"path": tool_master}); }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    crate::write_atomic(path, serde_json::to_string_pretty(&data).unwrap().as_bytes())
}
