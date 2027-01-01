//! C6: ランチャー自身の置き方と更新 (C0-2 案C)。画面に関わらない部分。
//!
//! ```text
//! <ホーム>\app\current.txt       いまの版の名前 1 行 ("python" なら Python 版)
//! <ホーム>\app\<版>\             launcher.exe・launcher-waiter.exe・manifest.txt …
//! <ローカル>\app\<版>\           写し終えた版 (完全に写し終えたものだけ、この名前になる)
//! <ローカル>\app\<版>.tmp-<番号>\ 写している途中
//! <ローカル>\app\last_home.txt   最後に使ったホーム
//! ```
//! 道はすべて `placement` から受け取る (案B に切り替えるときは placement だけ変える)。
//!
//! `manifest.txt` は 1 行 1 ファイル: `<大きさ>\t<SHA-256>\t<版のフォルダーからの道 (/ 区切り)>`。
//! Start.vbs は大きさだけを比べ (VBScript に SHA-256 が無い)、中身は launcher.exe が起動の最初に確かめる。

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::placement::Placement;

pub const MANIFEST: &str = "manifest.txt";
pub const PYTHON: &str = "python";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Current {
    /// Python 版を起動する
    Python,
    Version(String),
    /// 読めない (共有につながらない・空・形が違う)。理由
    Unreadable(String),
}

/// `current.txt` を読む
pub fn read_current(p: &Placement) -> Current {
    // この PC だけ先に入れ替えたとき (段階D): ローカルの current_local.txt が優先
    let local = p.local_app_dir().join("current_local.txt");
    let path = if local.is_file() { local } else { p.current_version_file() };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => return Current::Unreadable(format!("{} を読めません: {e}", path.display())),
    };
    let name = text.trim_start_matches('\u{feff}').lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    if name.eq_ignore_ascii_case(PYTHON) {
        return Current::Python;
    }
    if !valid_version_name(&name) {
        return Current::Unreadable(format!("current.txt の版の名前が正しくありません: {name:?}"));
    }
    Current::Version(name)
}

/// 版の名前: 英数字と . - _ だけ (道を外へ出す `..` や区切り文字を入れさせない)
pub fn valid_version_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.contains("..")
        && !name.contains(".tmp-")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
}

/// 版の名前を比べる (2.0.10 > 2.0.9。数字は数として、ほかは文字として)
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let split = |s: &str| s.split(|c| c == '.' || c == '-' || c == '_').map(str::to_string).collect::<Vec<_>>();
    let (x, y) = (split(a), split(b));
    for i in 0..x.len().max(y.len()) {
        let (l, r) = (x.get(i).map(String::as_str).unwrap_or(""), y.get(i).map(String::as_str).unwrap_or(""));
        let o = match (l.parse::<u64>(), r.parse::<u64>()) {
            (Ok(m), Ok(n)) => m.cmp(&n),
            (Ok(_), Err(_)) if r.is_empty() => Ordering::Greater,
            (Err(_), Ok(_)) if l.is_empty() => Ordering::Less,
            _ => l.cmp(r),
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub size: u64,
    pub sha256: String,
    /// 版のフォルダーからの道 (/ 区切り)
    pub path: String,
}

/// 版のフォルダーの中身から manifest を作る (ビルドのときに使う。manifest.txt 自身は入れない)
pub fn build_manifest(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<Entry>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let path = e.path();
        if e.file_type()?.is_dir() {
            walk(root, &path, out)?;
            continue;
        }
        let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        if rel == MANIFEST {
            continue;
        }
        let bytes = std::fs::read(&path)?;
        out.push(Entry { size: bytes.len() as u64, sha256: hex::encode(Sha256::digest(&bytes)), path: rel });
    }
    Ok(())
}

pub fn write_manifest(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let entries = build_manifest(dir)?;
    let text: String = entries.iter().map(|e| format!("{}\t{}\t{}\r\n", e.size, e.sha256, e.path)).collect();
    std::fs::write(dir.join(MANIFEST), text)?;
    Ok(entries)
}

pub fn read_manifest(dir: &Path) -> Result<Vec<Entry>, String> {
    let text = std::fs::read_to_string(dir.join(MANIFEST)).map_err(|e| format!("{MANIFEST} を読めません: {e}"))?;
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.splitn(3, '\t').collect();
        let bad = || format!("{MANIFEST} の {} 行目の形が違います", n + 1);
        if cols.len() != 3 {
            return Err(bad());
        }
        let size = cols[0].parse().map_err(|_| bad())?;
        let path = cols[2].to_string();
        if path.is_empty() || path.starts_with('/') || path.split('/').any(|s| s == ".." || s.is_empty()) || path.contains(':') {
            return Err(bad());
        }
        out.push(Entry { size, sha256: cols[1].to_ascii_lowercase(), path });
    }
    if out.is_empty() {
        return Err(format!("{MANIFEST} にファイルがありません"));
    }
    Ok(out)
}

fn file_of(dir: &Path, e: &Entry) -> PathBuf {
    e.path.split('/').fold(dir.to_path_buf(), |p, s| p.join(s))
}

/// 大きさだけ合うか (Start.vbs と同じ確かめ方)
pub fn sizes_match(dir: &Path) -> Result<(), String> {
    for e in read_manifest(dir)? {
        let len = std::fs::metadata(file_of(dir, &e)).map(|m| m.len()).map_err(|_| format!("{} がありません", e.path))?;
        if len != e.size {
            return Err(format!("{} の大きさが違います ({len} / {})", e.path, e.size));
        }
    }
    Ok(())
}

/// 中身まで合うか (launcher.exe が起動の最初に自分のフォルダーを確かめる)
pub fn verify_contents(dir: &Path) -> Result<(), String> {
    for e in read_manifest(dir)? {
        let bytes = std::fs::read(file_of(dir, &e)).map_err(|_| format!("{} がありません", e.path))?;
        if bytes.len() as u64 != e.size || hex::encode(Sha256::digest(&bytes)) != e.sha256 {
            return Err(format!("{} の中身が manifest と違います", e.path));
        }
    }
    Ok(())
}

/// ローカルにある、写し終えた版 (新しい順)。写している途中 (`.tmp-`) と manifest の合わないものは数えない
pub fn complete_local_versions(p: &Placement) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(p.local_app_dir()).into_iter().flatten().flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| valid_version_name(n))
        .filter(|n| sizes_match(&p.local_app_dir().join(n)).is_ok())
        .collect();
    v.sort_by(|a, b| compare_versions(b, a));
    v
}

/// その版をローカルへ写す (案C)。もう写し終えていれば何もしない。
/// 写す先は `<版>.tmp-<番号>`。大きさを manifest と比べ、合えば `<版>` に名前を変える (途中の状態を残さない)。
/// 失敗したら写しかけを消す (前の版には触らない)
pub fn install(p: &Placement, version: &str) -> Result<PathBuf, String> {
    if !valid_version_name(version) {
        return Err(format!("版の名前が正しくありません: {version:?}"));
    }
    let target = p.run_dir_for_version(version);
    if !p.copies_to_local() {
        sizes_match(&target)?;
        return Ok(target);
    }
    if sizes_match(&target).is_ok() {
        return Ok(target);
    }
    let source = p.source_dir_for_version(version);
    let entries = read_manifest(&source)?;
    std::fs::create_dir_all(p.local_app_dir()).map_err(|e| e.to_string())?;
    let tmp = (1..1000).map(|n| p.local_app_dir().join(format!("{version}.tmp-{n}"))).find(|d| !d.exists())
        .ok_or("写す途中のフォルダーを作れません")?;
    let result = (|| -> Result<(), String> {
        for e in entries.iter().map(|e| (file_of(&source, e), file_of(&tmp, e))).collect::<Vec<_>>() {
            if let Some(d) = e.1.parent() {
                std::fs::create_dir_all(d).map_err(|x| x.to_string())?;
            }
            std::fs::copy(&e.0, &e.1).map_err(|x| format!("{} を写せません: {x}", e.0.display()))?;
        }
        std::fs::copy(source.join(MANIFEST), tmp.join(MANIFEST)).map_err(|x| x.to_string())?;
        sizes_match(&tmp)?;
        if target.exists() {
            // 前に壊れた写しが残っている: 消してから置き換える
            std::fs::remove_dir_all(&target).map_err(|x| format!("壊れた写しを消せません: {x}"))?;
        }
        std::fs::rename(&tmp, &target).map_err(|x| format!("名前を変えられません: {x}"))
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    Ok(target)
}

/// Start.vbs (と launcher.exe の自分の確かめ) が決める、起動のしかた
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Python 版 (`pythonw launcher.py`)
    Python,
    /// この版のこの EXE を `--home <ホーム>` で
    Run { version: String, exe: PathBuf, home: PathBuf },
    /// 共有につながらない・写せない: 前の版を `--home <最後のホーム> --offline` で。理由も残す
    Offline { version: String, exe: PathBuf, home: PathBuf, reason: String },
    /// 起動できる版が1つも無い
    Nothing { reason: String },
}

pub const EXE: &str = if cfg!(windows) { "launcher.exe" } else { "launcher" };

/// 起動のしかたを決めて、必要なら写す (Start.vbs の 1〜7 と同じ)
pub fn prepare(p: &Placement) -> Plan {
    let fallback = |reason: String| -> Plan {
        // Start.vbs が書くと BOM が付く (ADODB.Stream の UTF-8)
        let home = std::fs::read_to_string(p.last_home_file()).ok()
            .map(|s| PathBuf::from(s.trim_start_matches('\u{feff}').trim())).filter(|h| !h.as_os_str().is_empty())
            .unwrap_or_else(|| p.home.clone());
        match complete_local_versions(p).into_iter().next() {
            Some(v) => Plan::Offline { exe: p.local_app_dir().join(&v).join(EXE), version: v, home, reason },
            None => Plan::Nothing { reason: format!("{reason} / 前の版もありません") },
        }
    };
    match read_current(p) {
        Current::Python => Plan::Python,
        Current::Unreadable(why) => fallback(why),
        Current::Version(v) => match install(p, &v) {
            Ok(dir) => {
                let _ = std::fs::create_dir_all(p.local_app_dir());
                let _ = crate::write_atomic(&p.last_home_file(), p.home.to_string_lossy().as_bytes());
                Plan::Run { exe: dir.join(EXE), version: v, home: p.home.clone() }
            }
            Err(why) => fallback(format!("{v} を写せません: {why}")),
        },
    }
}

/// ローカルの古い版を消す。**いま動いている版と、その1つ前は残す**。写しかけ (.tmp-) も、動いていないものは消す。
/// 消した版の名前を返す
pub fn prune(p: &Placement, running: &str) -> Vec<String> {
    if !p.copies_to_local() {
        return vec![];
    }
    let versions = complete_local_versions(p);
    let keep_previous = versions.iter().find(|v| compare_versions(v, running) == Ordering::Less).cloned();
    let mut removed = Vec::new();
    for e in std::fs::read_dir(p.local_app_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) || name == running || Some(&name) == keep_previous.as_ref() {
            continue;
        }
        let is_version = valid_version_name(&name);
        let is_tmp = name.contains(".tmp-");
        if (is_version || is_tmp) && std::fs::remove_dir_all(e.path()).is_ok() {
            removed.push(name);
        }
    }
    removed.sort();
    removed
}

/// launcher.exe が起動の最初に行う、自分のフォルダーの確かめ (SHA-256)。
/// 合わなければ、それがローカルの写し (`<ローカル>\app\<版>`) のときだけ消して Err を返す
/// (呼び出し側は Start.vbs をもう一度起動する。次の起動で写し直される)。共有の版のフォルダーは消さない
pub fn self_check(p: &Placement, exe_dir: &Path) -> Result<(), String> {
    match verify_contents(exe_dir) {
        Ok(()) => Ok(()),
        Err(why) => {
            let local = p.local_app_dir();
            let inside = exe_dir.parent().map(|d| same_dir(d, &local)).unwrap_or(false);
            if inside && p.copies_to_local() {
                let _ = std::fs::remove_dir_all(exe_dir);
                Err(format!("{why} (ローカルの写しを消しました。写し直します)"))
            } else {
                Err(why)
            }
        }
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// 動いているランチャーが 10 分ごとに見る: current.txt が自分の版と違えば、その版の名前 (勝手には閉じない)
pub fn newer_version(p: &Placement, mine: &str) -> Option<String> {
    match read_current(p) {
        Current::Version(v) if v != mine => Some(v),
        Current::Python => Some(PYTHON.into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 一式ごとの版の順() {
        for (new, old) in [("2.0.0-alpha.2.270101.0437", "2.0.0-alpha.2"), ("2.0.0-alpha.2.270102.0001", "2.0.0-alpha.2.270101.2359"), ("2.0.0-alpha.2", "2.0.0-alpha.1")] {
            assert!(compare_versions(new, old).is_gt(), "{new} {old}");
            assert!(valid_version_name(new));
        }
    }

    #[test]
    fn 版の名前を比べる() {
        assert_eq!(compare_versions("2.0.10", "2.0.9"), Ordering::Greater);
        assert_eq!(compare_versions("2.0.0", "2.0.0"), Ordering::Equal);
        assert_eq!(compare_versions("2.0", "2.0.1"), Ordering::Less);
        assert!(valid_version_name("2.0.0-alpha.1"));
        for bad in ["", "..", "../x", "a\\b", "a/b", "2.0.tmp-1", "C:x"] {
            assert!(!valid_version_name(bad), "{bad}");
        }
    }
}

/// 共有のホームへ版を置く (配る): `<ホーム>\app\<版>.tmp-<番号>` へ写し、manifest を書き、`<版>` に名前を変える。
/// 動いている版には触らない (足すだけ)。もうある版は置き直さない
pub fn publish(home: &Path, version: &str, from: &Path) -> Result<PathBuf, String> {
    if !valid_version_name(version) {
        return Err(format!("版の名前が正しくありません: {version:?}"));
    }
    let app = home.join("app");
    let target = app.join(version);
    if target.exists() {
        return Err(format!("{version} はもう置いてあります (置き直すときは別の版の名前にしてください)"));
    }
    std::fs::create_dir_all(&app).map_err(|e| e.to_string())?;
    let tmp = (1..1000).map(|n| app.join(format!("{version}.tmp-{n}"))).find(|d| !d.exists()).ok_or("写す途中のフォルダーを作れません")?;
    let r = (|| -> Result<(), String> {
        copy_tree(from, &tmp)?;
        let _ = std::fs::remove_file(tmp.join(MANIFEST));
        write_manifest(&tmp).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &target).map_err(|e| e.to_string())
    })();
    if let Err(e) = r {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    Ok(target)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
        let t = to.join(e.file_name());
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) { copy_tree(&e.path(), &t)?; }
        else { std::fs::copy(e.path(), &t).map_err(|x| format!("{} を写せません: {x}", e.path().display()))?; }
    }
    Ok(())
}

/// 共有の current.txt を書く (全 PC の次の起動で、その版になる。"python" なら Python 版に戻る)
pub fn set_current(home: &Path, value: &str) -> Result<(), String> {
    if !value.eq_ignore_ascii_case(PYTHON) && !(valid_version_name(value) && sizes_match(&home.join("app").join(value)).is_ok()) {
        return Err(format!("{value} は、共有に置いた完全な版ではありません"));
    }
    std::fs::create_dir_all(home.join("app")).map_err(|e| e.to_string())?;
    crate::write_atomic(&home.join("app").join("current.txt"), value.as_bytes()).map_err(|e| e.to_string())
}

/// この PC だけの版 (段階D の入れ替え)。共有の current.txt より優先。None で消す (共有の current.txt に戻る)
pub fn set_local_current(p: &Placement, value: Option<&str>) -> Result<(), String> {
    let path = p.local_app_dir().join("current_local.txt");
    match value {
        Some(v) => {
            std::fs::create_dir_all(p.local_app_dir()).map_err(|e| e.to_string())?;
            crate::write_atomic(&path, v.as_bytes()).map_err(|e| e.to_string())
        }
        None => { let _ = std::fs::remove_file(path); Ok(()) }
    }
}
