//! ツールのフォルダーから素性を読む (Python 版 `tool_registry.probe_tool_folder`・`recommend_start_args`・
//! `declared_port`・`script_app_id`・`exe_app_id`・`web_app_id`・`sniff_port` と同じ決まり)。
//! ［＋ ツールを追加］とマスタの反映で、アプリID・表示名・ポート・画面の種類を**利用者に手で写させない**ため。

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub const NO_BROWSER_ARG: &str = "--no-browser";
pub const ENTRY_SUFFIXES: [&str; 3] = [".bat", ".vbs", ".exe"];
const OTHER_CONFIG_NAMES: [&str; 2] = ["app_config.json", "settings.json"];
const WINDOW_LIBRARIES: [&str; 2] = ["tkinter", "pygame"];
const WEB_MARKS: [&str; 6] = ["flask", "waitress", "http.server", "bottle", "uvicorn", "fastapi"];
const ENTRY_SCRIPTS: [&str; 5] = ["run_waitress.py", "start_app.py", "server.py", "app.py", "main.py"];
const SKIP_DIRS: [&str; 11] = [".git", "venv", ".venv", "env", "__pycache__", "node_modules", "site-packages", "Lib", "Scripts", "dist", "build"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub app_id: String,
    pub display_name: String,
    pub version: String,
    pub port: i64,
    /// exe の app.json のポート (ブラウザー版のもの)
    pub browser_port: i64,
    pub role_ports: Vec<(String, i64)>,
    /// "browser" / "app" / "" (分からない)
    pub ui_mode: String,
    /// "desktop" / "plain-web" / "tauri" / ""
    pub kind: String,
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default()
}

fn slug(text: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || "._-".contains(c) {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

pub fn script_app_id(entry: &Path) -> String {
    let s = slug(&entry.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    format!("app.{}", if s.is_empty() { "tool".into() } else { s })
}

pub fn exe_app_id(entry: &Path) -> String {
    let s = slug(&entry.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    format!("exe.{}", if s.is_empty() { "app".into() } else { s })
}

pub fn web_app_id(entry: &Path) -> String {
    let s = slug(&entry.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    format!("web.{}", if s.is_empty() { "tool".into() } else { s })
}

/// 先頭を読む (UTF-8、だめなら CP932 相当として ASCII 以外を落とさずに置き換える)
pub fn read_text_head(path: &Path, limit: usize) -> String {
    use std::io::Read;
    let Ok(f) = std::fs::File::open(path) else { return String::new() };
    let mut data = Vec::new();
    let _ = f.take(limit as u64).read_to_end(&mut data);
    String::from_utf8(data.clone()).unwrap_or_else(|_| String::from_utf8_lossy(&data).into_owned())
}

fn first_port(server: Option<&Value>) -> i64 {
    let Some(Value::Object(s)) = server else { return 0 };
    if let Some(p) = s.get("port").and_then(Value::as_i64).filter(|p| *p > 0) {
        return p;
    }
    if let Some(Value::Object(roles)) = s.get("roles") {
        for r in roles.values() {
            if let Some(p) = r.get("port").and_then(Value::as_i64).filter(|p| *p > 0) {
                return p;
            }
        }
    }
    0
}

fn role_ports(server: Option<&Value>) -> Vec<(String, i64)> {
    let Some(Value::Object(s)) = server else { return vec![] };
    let Some(Value::Object(roles)) = s.get("roles") else { return vec![] };
    roles.iter().filter_map(|(k, r)| r.get("port").and_then(Value::as_i64).filter(|p| *p > 0).map(|p| (k.clone(), p))).collect()
}

/// 起動ファイルの近くの素性のファイル (config/app.json など)。app.json と同じ形にそろえる
pub fn read_app_json(entry: &Path) -> Map<String, Value> {
    let folder = entry.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut candidates: Vec<(PathBuf, bool)> = vec![(folder.join("config").join("app.json"), false)];
    if ext(entry) == ".exe" {
        candidates.push((folder.join("app.json"), false));
        if let Some(up) = folder.parent() {
            candidates.push((up.join("config").join("app.json"), false));
        }
    }
    for n in OTHER_CONFIG_NAMES {
        candidates.push((folder.join("config").join(n), true));
    }
    for (c, needs_id) in candidates {
        let Ok(text) = std::fs::read_to_string(&c) else { continue };
        let Ok(Value::Object(mut raw)) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else { continue };
        if needs_id && raw.get("app_id").and_then(Value::as_str).map(str::trim).unwrap_or("").is_empty() {
            continue;
        }
        if raw.get("display_name").and_then(Value::as_str).map(str::trim).unwrap_or("").is_empty() {
            if let Some(n) = raw.get("app_name").cloned() {
                raw.insert("display_name".into(), n);
            }
        }
        if !matches!(raw.get("server"), Some(Value::Object(_))) {
            if let Some(p) = raw.get("port").and_then(Value::as_i64).filter(|p| *p > 0) {
                let retry = raw.get("port_retry").or(raw.get("port_fallback_count")).cloned().unwrap_or(Value::from(0));
                raw.insert("server".into(), serde_json::json!({"port": p, "port_retry": retry}));
            }
        }
        return raw;
    }
    Map::new()
}

/// その起動ファイルのツールの入口 (launcher_check.bat など) があるか
fn has_entries(entry: &Path) -> bool {
    let folder = entry.parent().map(Path::to_path_buf).unwrap_or_default();
    ["launcher_check.bat", "launcher_stop.bat", "launcher.json"].iter().any(|n| folder.join(n).is_file())
}

fn py_scripts(folder: &Path, max: usize) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| ext(p) == ".py" && p.is_file()).collect();
    v.sort();
    v.truncate(max);
    v
}

fn requires_window_library(folder: &Path) -> bool {
    read_text_head(&folder.join("requirements.txt"), 20_000).lines().any(|l| {
        let name = l.trim().to_lowercase();
        let name = name.split(|c: char| "<>=!~;[".contains(c) || c.is_whitespace()).next().unwrap_or("").to_string();
        name == "pygame" || name == "pygame-ce"
    })
}

/// 起動ファイル (bat / vbs) が、自分の窓を出す Python のツールを起こすか
pub fn looks_like_desktop_app(entry: &Path) -> bool {
    if !entry.is_file() || has_entries(entry) {
        return false;
    }
    let folder = entry.parent().map(Path::to_path_buf).unwrap_or_default();
    let texts: Vec<String> = py_scripts(&folder, 20).iter().map(|s| read_text_head(s, 200_000)).collect();
    if !(texts.iter().any(|t| WINDOW_LIBRARIES.iter().any(|l| t.contains(l))) || requires_window_library(&folder)) {
        return false;
    }
    let declared = read_app_json(entry);
    if declared.get("app_id").and_then(Value::as_str).map(|s| !s.is_empty()).unwrap_or(false) && first_port(declared.get("server")) == 0 {
        return true;
    }
    !texts.iter().any(|t| t.contains(NO_BROWSER_ARG))
}

fn readme_title(folder: &Path) -> String {
    for line in read_text_head(&folder.join("README.md"), 4000).lines() {
        if let Some(t) = line.strip_prefix("# ") {
            return t.trim().to_string();
        }
    }
    for line in read_text_head(&folder.join("README.txt"), 4000).lines() {
        let t = line.trim();
        if t.is_empty() || !t.chars().any(|c| c.is_ascii_alphanumeric() || ('\u{3040}'..='\u{30ff}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c)) {
            continue;
        }
        let cut = [" (", " （", "  (", "  （"].iter().filter_map(|m| t.find(m)).min().unwrap_or(t.len());
        return t[..cut].trim().chars().take(40).collect();
    }
    String::new()
}

/// 素性のファイルが無い Web のツールの、プログラムに書いてあるポート (無ければ 0)
pub fn sniff_port(folder: &Path) -> i64 {
    let scripts = py_scripts(folder, 30);
    let mut ordered: Vec<PathBuf> = ENTRY_SCRIPTS.iter().map(|n| folder.join(n)).filter(|p| scripts.contains(p)).collect();
    ordered.extend(scripts.iter().filter(|s| !ordered.contains(s)).cloned().collect::<Vec<_>>());
    let texts: Vec<String> = ordered.iter().map(|s| read_text_head(s, 200_000)).collect();
    if !texts.iter().any(|t| { let l = t.to_lowercase(); WEB_MARKS.iter().any(|m| l.contains(m)) }) {
        return 0;
    }
    for t in &texts {
        for line in t.lines() {
            // PORT = 5000
            let s = line.trim_start();
            if let Some(rest) = s.strip_prefix("PORT") {
                let rest = rest.trim_start();
                if let Some(v) = rest.strip_prefix('=') {
                    let digits: String = v.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
                    let after = v.trim_start()[digits.len()..].trim();
                    if (2..=5).contains(&digits.len()) && (after.is_empty() || after.starts_with('#')) {
                        if let Ok(p) = digits.parse::<i64>() {
                            if (1024..=65535).contains(&p) { return p; }
                        }
                    }
                }
            }
        }
        for call in ["serve(", ".run("] {
            let mut from = 0;
            while let Some(i) = t[from..].find(call) {
                let start = from + i + call.len();
                let end = t[start..].find(')').map(|e| start + e).unwrap_or(t.len());
                let inside = &t[start..end];
                if let Some(j) = inside.find("port") {
                    let rest = inside[j + 4..].trim_start();
                    if let Some(v) = rest.strip_prefix('=') {
                        let digits: String = v.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
                        if let Ok(p) = digits.parse::<i64>() {
                            if (2..=5).contains(&digits.len()) && (1024..=65535).contains(&p) { return p; }
                        }
                    }
                }
                from = end.max(start);
            }
        }
    }
    0
}

/// exe の版情報の番号 (`1.2.3.0`)。読めなければ空
pub fn file_version(entry: &Path) -> String {
    #[cfg(windows)]
    unsafe {
        use windows::core::HSTRING;
        use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO};
        let path = HSTRING::from(entry.as_os_str());
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 { return String::new(); }
        let mut buf = vec![0u8; size as usize];
        if GetFileVersionInfoW(&path, Some(0), size, buf.as_mut_ptr() as *mut _).is_err() { return String::new(); }
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(buf.as_ptr() as *const _, &HSTRING::from("\\"), &mut ptr, &mut len).as_bool() || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>() {
            return String::new();
        }
        let i = std::ptr::read_unaligned(ptr as *const VS_FIXEDFILEINFO);
        return format!("{}.{}.{}.{}", i.dwFileVersionMS >> 16, i.dwFileVersionMS & 0xffff, i.dwFileVersionLS >> 16, i.dwFileVersionLS & 0xffff);
    }
    #[cfg(not(windows))]
    {
        let _ = entry;
        String::new()
    }
}

/// exe の版情報の名前 (FileDescription)。読めなければ空
pub fn file_description(entry: &Path) -> String {
    #[cfg(windows)]
    {
        return win_file_description(entry).unwrap_or_default();
    }
    #[cfg(not(windows))]
    {
        let _ = entry;
        String::new()
    }
}

#[cfg(windows)]
fn win_file_description(entry: &Path) -> Option<String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let path = HSTRING::from(entry.as_os_str());
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 { return None; }
        let mut buf = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, Some(0), size, buf.as_mut_ptr() as *mut _).ok()?;
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(buf.as_ptr() as *const _, &HSTRING::from("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() || len < 4 {
            return None;
        }
        let lang = *(ptr as *const u16);
        let cp = *((ptr as *const u16).add(1));
        let key = HSTRING::from(format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription"));
        if !VerQueryValueW(buf.as_ptr() as *const _, &key, &mut ptr, &mut len).as_bool() || len == 0 {
            return None;
        }
        let s = PCWSTR(ptr as *const u16).to_string().ok()?;
        let s = s.trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

/// Tauri で作った exe か (中に tauri の印がある)
pub fn looks_like_tauri(entry: &Path) -> bool {
    let data = read_text_head(entry, 30_000_000);
    data.contains("tauri") || data.contains("Tauri")
}

/// 起動ファイルから素性を読む (Python 版と同じ順)
pub fn probe_tool_folder(start_command: &str) -> Found {
    let path = start_command.trim().trim_matches('"');
    if path.is_empty() {
        return Found::default();
    }
    let entry = Path::new(path);
    let mut f = Found::default();
    let raw = read_app_json(entry);
    if !raw.is_empty() {
        let s = |k: &str| raw.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
        f.app_id = s("app_id");
        f.display_name = s("display_name");
        f.version = s("version");
        f.port = first_port(raw.get("server"));
        let roles = role_ports(raw.get("server"));
        if roles.len() > 1 {
            f.role_ports = roles;
        }
        if let Some(m) = raw.get("ui_mode").and_then(Value::as_str).filter(|m| *m == "browser" || *m == "app") {
            f.ui_mode = m.into();
        }
    }
    let folder = entry.parent().map(Path::to_path_buf).unwrap_or_default();
    if ext(entry) != ".exe" {
        if f.port == 0 && f.ui_mode.is_empty() && looks_like_desktop_app(entry) {
            f.ui_mode = "app".into();
            f.kind = "desktop".into();
            if f.display_name.is_empty() {
                f.display_name = { let t = readme_title(&folder); if t.is_empty() { folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { t } };
            }
            if f.app_id.is_empty() {
                f.app_id = script_app_id(entry);
            }
        } else if raw.is_empty() && f.port == 0 && f.ui_mode.is_empty() {
            let p = sniff_port(&folder);
            if p > 0 {
                f.port = p;
                f.kind = "plain-web".into();
                f.display_name = { let t = readme_title(&folder); if t.is_empty() { folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { t } };
                f.app_id = web_app_id(entry);
            }
        }
        return f;
    }
    if f.port > 0 {
        f.browser_port = f.port;
        f.port = 0;
    }
    if f.ui_mode.is_empty() {
        f.ui_mode = "app".into();
        if looks_like_tauri(entry) {
            f.kind = "tauri".into();
        }
    }
    if f.display_name.is_empty() {
        let d = file_description(entry);
        f.display_name = if d.is_empty() { entry.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { d };
    }
    if f.app_id.is_empty() {
        f.app_id = exe_app_id(entry);
    }
    f
}

/// ツール自身の設定が言う待ち受けのポート (言い切れなければ 0)
pub fn declared_port(start_command: &str) -> i64 {
    let path = start_command.trim().trim_matches('"');
    if path.is_empty() || ext(Path::new(path)) == ".exe" {
        return 0;
    }
    let f = probe_tool_folder(path);
    if !f.role_ports.is_empty() { 0 } else { f.port }
}

fn bat_forwards_args(path: &Path) -> bool {
    let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    text.contains("%*") || (1..=9).any(|n| text.contains(&format!("%{n}")))
}

fn mentions_no_browser(folder: &Path) -> bool {
    let mark = NO_BROWSER_ARG.as_bytes();
    let mut scanned = 0usize;
    let mut stack = vec![(folder.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        entries.sort();
        for e in entries {
            if e.is_dir() {
                let name = e.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if depth < 3 && !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push((e, depth + 1));
                }
                continue;
            }
            if ![".py", ".bat", ".vbs", ".cmd"].contains(&ext(&e).as_str()) {
                continue;
            }
            scanned += 1;
            if scanned > 400 {
                return false;
            }
            let mut data = Vec::new();
            use std::io::Read;
            if let Ok(f) = std::fs::File::open(&e) {
                let _ = f.take(1_000_000).read_to_end(&mut data);
            }
            if data.windows(mark.len()).any(|w| w == mark) {
                return true;
            }
        }
    }
    false
}

/// 起動引数に何を入れればよいか。(起動引数, 理由)
pub fn recommend_start_args(start_command: &str) -> (String, String) {
    let path = PathBuf::from(start_command.trim().trim_matches('"'));
    if !path.is_file() {
        return (String::new(), "起動ファイルが見つからないため、判定できません".into());
    }
    let kind = ext(&path);
    if kind == ".exe" {
        if probe_tool_folder(&path.to_string_lossy()).ui_mode == "app" {
            return (String::new(), "自分で窓を出すアプリなので、起動引数は要りません。ランチャーはブラウザーを開かず、アプリの窓を前に出します".into());
        }
        let data = std::fs::read(&path).unwrap_or_default();
        if data.windows(NO_BROWSER_ARG.len()).any(|w| w == NO_BROWSER_ARG.as_bytes()) {
            return (NO_BROWSER_ARG.into(), "exe が --no-browser を受け付けるので入れました。画面はランチャーが開き、止めるとき閉じます".into());
        }
        return (String::new(), "exe の中に --no-browser が見つからないため、空にしました。画面はツールが自分で開きます".into());
    }
    if probe_tool_folder(&path.to_string_lossy()).ui_mode == "app" {
        return (String::new(), "自分で窓を出すアプリなので、起動引数は要りません。ランチャーはブラウザーを開かず、アプリの窓を前に出します".into());
    }
    if kind == ".vbs" {
        return (String::new(), "起動引数は空にしました (Start.vbs はブラウザー版です。画面はツールが、ふだんのブラウザーのタブに開きます)".into());
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !(kind == ".bat" && bat_forwards_args(&path)) {
        return (String::new(), format!("起動引数は空にしました ({name} が引数をツールへ渡さないため)"));
    }
    if !mentions_no_browser(path.parent().unwrap_or(Path::new("."))) {
        return (String::new(), "起動引数は空にしました (ツールが --no-browser を知らないため)".into());
    }
    (NO_BROWSER_ARG.into(), "起動引数に --no-browser を入れました (画面はランチャー専用の窓に開き、止めるとき閉じます)".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_と同じアプリid() {
        assert_eq!(script_app_id(Path::new("C:/t/Photo Cleaner!/start.bat")), "app.photo-cleaner");
        assert_eq!(exe_app_id(Path::new("C:/t/NEON COIL ZERO.exe")), "exe.neon-coil-zero");
        assert_eq!(web_app_id(Path::new("C:/t/日報/start.bat")), "web.tool");
    }

    #[test]
    fn app_json_から読む() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("config")).unwrap();
        std::fs::write(d.path().join("config/app.json"), r#"{"app_id":"nlm.x","display_name":"見本","version":"1.2","server":{"roles":{"a":{"port":8713},"b":{"port":8723}}}}"#).unwrap();
        std::fs::write(d.path().join("start.bat"), "@echo off\r\npython app.py %*\r\n").unwrap();
        let f = probe_tool_folder(&d.path().join("start.bat").to_string_lossy());
        assert_eq!((f.app_id.as_str(), f.display_name.as_str(), f.port, f.role_ports.len()), ("nlm.x", "見本", 8713, 2));
        assert_eq!(declared_port(&d.path().join("start.bat").to_string_lossy()), 0, "役割でポートが違えば言い切らない");
    }

    #[test]
    fn 起動引数の勧め() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("start.bat"), "@echo off\r\npython app.py %*\r\n").unwrap();
        std::fs::write(d.path().join("app.py"), "if '--no-browser' in sys.argv: pass\n").unwrap();
        assert_eq!(recommend_start_args(&d.path().join("start.bat").to_string_lossy()).0, NO_BROWSER_ARG);
        std::fs::write(d.path().join("Start.vbs"), "x").unwrap();
        assert_eq!(recommend_start_args(&d.path().join("Start.vbs").to_string_lossy()).0, "");
    }

    #[test]
    fn ポートを書いた_web_のツール() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("app.py"), "from flask import Flask\nPORT = 5050\n").unwrap();
        assert_eq!(sniff_port(d.path()), 5050);
    }
}
