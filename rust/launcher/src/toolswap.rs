//! ツールの zip から、この PC のツールを新しい版・新しい方式に入れ替える (`ツールを入れ替える.bat`)。元に戻す・全部の PC に広げるもここ。
//! 画面 (聞く・選ぶ) とランチャーの閉じる/起動し直すは呼び出し側 (ui) が行う。
//!
//! * 置く所は共有の `app\tools\<app_id>\<版>\` (いまのフォルダーとは別。いまのフォルダーは読むだけで、変えない・消さない)。
//!   1台で確かめた場所のまま、全部の PC に広げられる
//! * この PC だけの切り替えは設定DB の中だけ (`swaps`)。共有のマスタは変えない
//! * 何かに失敗したら、この回に置いたものを片付け、設定は変えない
//! * 画面に出す文・記録に、設定の値 (パスワードなど) は書かない

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::contract::{self, LaunchResult, Mode, Spec, StopKind};
use crate::deploy::{self, Entry};
use crate::legacy;
use crate::master;
use crate::master_write;
use crate::placement::Placement;
use crate::probe;
use crate::runstate;
use crate::settings::{backup_copy, Contract, Settings, Tool};
use crate::swaps::{self, Pin, Spread};
use crate::tools::{self, Stopped};
use crate::trace::Trace;

/// zip の中の EXE に聞く (`--status`) ときに待つ時間。共有から初めて動かすと、ウイルス対策の検査で遅いことがある
const ASK_TIMEOUT: Duration = Duration::from_secs(30);
/// 1つのツールの写しを残す数
const KEEP_BACKUPS: usize = 5;
/// zip を展開した大きさの上限 (壊れた zip・取り違えで共有をあふれさせない)
const MAX_TOTAL: u64 = 4 * 1024 * 1024 * 1024;
/// 契約 v1 の EXE には、このどちらかが入っている。無い EXE は動かさない (知らない引数で動き出すツールがある)。
/// 引数の名前は、コンパイラが比較を数値に変えると EXE に残らないことがある。環境変数の名前 (§9) は OS に渡すので必ず残る
const MARKS: [&[u8]; 2] = [b"launcher-protocol", b"LAUNCHER_CONTRACT_TEST_BUSY"];
const NOT_TOOLS: [&str; 3] = ["launcher.exe", "launcher-waiter.exe", "launcher-cli.exe"];

/// ツールごとの、手元の設定・DB のフォルダー (`%LOCALAPPDATA%` の下の名前)
const LOCAL_DIRS: [(&str, &[&str]); 14] = [
    ("nlm.all-tools", &["AllTools", "NippouTool", "InspectionSheetPrint", "KanbanSystem", "LineCalendar"]),
    ("nlm.coil-packing-tools", &["CoilPackingTools", "CoilMaterialTool", "PackingDetails", "PackingPenaLabel"]),
    ("nlm.packaging-tool", &["PackagingTool"]),
    ("all-lines-graph-analysis", &["AllLinesGraph"]),
    ("nlm.db-viewer", &["DBViewer"]),
    ("nlm.excel-csv-converter", &["ExcelCsvConverter"]),
    ("nlm.file-list-tool", &["FileListTool"]),
    ("nlm.aim-inspection", &["AIM検査データツール"]),
    ("photo-cleaner", &["PhotoCleaner"]),
    ("nlm.ainput-collect", &["AinputCollect"]),
    ("CoilPackagingSpec", &["CoilPackagingSpec"]),
    ("nlm.excel-format-converter", &["ExcelFormatConverter"]),
    ("dodge-chaos", &["DodgeChaos"]),
    ("nlm.uf-kensa", &["UFKensa"]),
];
/// 同じく `%USERPROFILE%` の下の名前
const PROFILE_DIRS: [(&str, &str); 2] = [("RNEConverter", "RNEConverter"), ("actuals-dashboard", "ActualsDashboard")];
/// 写さないもの: なくても作り直せるもの・とても大きくなるもの
const SKIP_DIRS: [&str; 9] = ["logs", "pycache", "__pycache__", "backup", "work", "browser", "ebwebview", "webview2", "node_modules"];

/// ツールのフォルダーの中の config に、現場で直した設定を持つツール。新しい版へ引き継ぐファイル。
/// `merge`: 新しい版の JSON に、いまの値を重ねる (版の番号などは新しい版のまま) / `take`: いまのファイルをそのまま使う
struct Carry {
    app_id: &'static str,
    merge: &'static [&'static str],
    take: &'static [&'static str],
}
const CARRY: [Carry; 5] = [
    Carry { app_id: "photo-cleaner", merge: &["config/settings.json"], take: &[] },
    Carry { app_id: "actuals-dashboard", merge: &["config/settings.json"], take: &["config/credentials.json"] },
    Carry { app_id: "CoilPackagingSpec", merge: &["config/coilmaster.json", "config/app_config.json", "config/maintenance.json", "config/vba_compat.json"], take: &[] },
    Carry { app_id: "nlm.ainput-collect", merge: &["config/ainput.json"], take: &["config/端末IDマスタ.csv"] },
    Carry { app_id: "RNEConverter", merge: &["config/settings.json"], take: &["config/rne_list.json", "config/backup_list.json"] },
];
const NEW_WINS: [&str; 5] = ["version", "app_id", "app_name", "display_name", "schema_version"];

fn io(what: &str) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

fn sha(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| hex::encode(Sha256::digest(b)))
}

/// 共有のフォルダーの名前の付け替えは、ウイルス対策などが触っている間だけ失敗することがある。少し待ってやり直す
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut n = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(_) if n < 60 && from.exists() && !to.exists() => { n += 1; std::thread::sleep(Duration::from_millis(500)); }
            r => return r,
        }
    }
}

fn remove_tree(dir: &Path) {
    for _ in 0..40 {
        if std::fs::remove_dir_all(dir).is_ok() || !dir.exists() { return; }
        std::thread::sleep(Duration::from_millis(250));
    }
}

// ------------------------------------------------------------------ zip
/// 展開した zip の中の、ツール1つ。落とすと展開した所を片付ける
#[derive(Debug)]
pub struct Found {
    stage: PathBuf,
    /// EXE のあるフォルダー (これがツールのフォルダーになる)
    root: PathBuf,
    pub exe_name: String,
    /// EXE が答えた app_id
    pub app_id: String,
    pub version: String,
    files: Vec<Entry>,
}

impl Drop for Found {
    fn drop(&mut self) {
        remove_tree(&self.stage);
    }
}

struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() { remove_tree(&self.0); }
    }
}

/// zip の中の名前。UTF-8 の印があるか UTF-8 として読めればそれ、ほかは日本語の Windows の文字コード
fn entry_name(raw: &[u8]) -> String {
    match std::str::from_utf8(raw) {
        Ok(t) => t.to_string(),
        Err(_) => encoding_rs::SHIFT_JIS.decode(raw).0.into_owned(),
    }
}

/// フォルダーの外へ出る名前・使えない名前は受け取らない
fn safe_path(name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    if name.starts_with('/') || name.contains('\0') { return None; }
    let mut out = PathBuf::new();
    for part in name.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." || part.contains(':') { return None; }
        out.push(part);
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

pub fn extract(zip: &Path, to: &Path) -> Result<(), String> {
    let f = std::fs::File::open(zip).map_err(io("zip を開けません"))?;
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| format!("zip として読めません (壊れているか、zip ではありません): {e}"))?;
    let mut total = 0u64;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| format!("zip の中身を読めません (パスワード付きか、壊れています): {e}"))?;
        let name = entry_name(e.name_raw());
        let rel = safe_path(&name).ok_or_else(|| format!("zip の中に、使えない名前のファイルがあります: {name}"))?;
        let target = to.join(rel);
        if e.is_dir() || name.ends_with('/') || name.ends_with('\\') {
            std::fs::create_dir_all(&target).map_err(io("展開できません"))?;
            continue;
        }
        if let Some(d) = target.parent() { std::fs::create_dir_all(d).map_err(io("展開できません"))?; }
        let size = e.size();
        total += size;
        if total > MAX_TOTAL { return Err("zip の中身が大きすぎます".into()); }
        let mut out = std::fs::File::create(&target).map_err(|x| format!("展開できません: {}: {x}", target.display()))?;
        let n = std::io::copy(&mut e.by_ref().take(size + 1), &mut out).map_err(|x| format!("展開できません (zip が壊れているか、空きが足りません): {name}: {x}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = out.set_permissions(std::fs::Permissions::from_mode(0o755));
        }
        if n != size { return Err(format!("zip が壊れています: {name}")); }
    }
    Ok(())
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let mut list: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    list.sort();
    for p in &list { if p.is_file() { out.push(p.clone()); } }
    if depth > 0 { for p in &list { if p.is_dir() { walk(p, depth - 1, out); } } }
}

fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension().map(|e| e.eq_ignore_ascii_case(ext)).unwrap_or(false)
}
fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn tool_exes(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk(dir, 4, &mut files);
    files.into_iter().filter(|p| has_ext(p, "exe") && !NOT_TOOLS.iter().any(|n| file_name(p).eq_ignore_ascii_case(n)))
        .filter(|p| std::fs::read(p).map(|b| MARKS.iter().any(|m| contains(&b, m))).unwrap_or(false)).collect()
}

/// 版: EXE の版情報 → config の "version" → 無ければ中身から作った印
fn version_of(exe: &Path) -> String {
    let clean = |v: String| {
        let mut v = v.trim().to_string();
        while v.ends_with(".0") && v.matches('.').count() > 2 { v.truncate(v.len() - 2); }
        v
    };
    let mut all = vec![clean(probe::file_version(exe))];
    for n in ["app.json", "app_config.json"] {
        let t = exe.parent().map(|d| d.join("config").join(n)).and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let v: Value = serde_json::from_str(t.trim_start_matches('\u{feff}')).unwrap_or(Value::Null);
        all.push(v.get("version").and_then(Value::as_str).unwrap_or("").trim().to_string());
    }
    all.into_iter().find(|v| deploy::valid_version_name(v) && v != "0.0.0")
        .unwrap_or_else(|| format!("x-{}", sha(exe).unwrap_or_default().chars().take(8).collect::<String>()))
}

/// zip を共有の作業場所へ展開し、中の EXE に app_id を聞く。見分けられなければ理由 (何も残さない)
pub fn inspect(p: &Placement, zip: &Path) -> Result<Found, String> {
    if !zip.is_file() || !has_ext(zip, "zip") {
        return Err(format!("zip のファイルではありません: {}", zip.display()));
    }
    let tools_dir = p.shared_tools_dir();
    std::fs::create_dir_all(&tools_dir).map_err(|e| format!("共有のフォルダーに書けません: {} ({e})", tools_dir.display()))?;
    let n = (1..1000).find(|n| !tools_dir.join(format!("_{}-{n}", std::process::id())).exists()).ok_or("作業の場所を作れません")?;
    let mut stage = Stage(tools_dir.join(format!("_{}-{n}", std::process::id())));
    let mut dir = stage.0.join("0");
    std::fs::create_dir_all(&dir).map_err(io("作業の場所を作れません"))?;
    extract(zip, &dir)?;
    // 中に zip が1つだけあれば、それを開く (Actions の zip の中に、配る zip が入っていることがある)
    let mut files = Vec::new();
    walk(&dir, 3, &mut files);
    let inner: Vec<&PathBuf> = files.iter().filter(|f| has_ext(f, "zip")).collect();
    if inner.len() > 1 {
        return Err(format!("zip の中に、zip が {} 個あります (いくつかのツールをまとめたものです)。\n展開して、入れ替えるツールの zip を1つだけ選んでください。", inner.len()));
    }
    if let [one] = inner[..] {
        let next = stage.0.join("1");
        std::fs::create_dir_all(&next).map_err(io("作業の場所を作れません"))?;
        extract(one, &next)?;
        if !tool_exes(&next).is_empty() { dir = next; }
    }
    let exes = tool_exes(&dir);
    if exes.is_empty() {
        let mut any = Vec::new();
        walk(&dir, 4, &mut any);
        return Err(if any.iter().any(|f| has_ext(f, "exe")) { "zip の中の EXE は、新しい方式 (連携契約 v1) のツールではありません。".into() }
                   else { "zip の中に、ツールの EXE がありません。Python 版や、ソースの zip ではないか確かめてください。".to_string() });
    }
    let mut answers: Vec<(PathBuf, String)> = Vec::new();
    let mut silent = Vec::new();
    for exe in exes {
        let spec = Spec { app_id: String::new(), program: exe.clone(), prefix: vec![], mode: Mode::Desktop, envs: vec![], window_probe: contract::real_window_probe() };
        let st = contract::status_within(&spec, ASK_TIMEOUT);
        if st.app_id.trim().is_empty() { silent.push(file_name(&exe)); } else { answers.push((exe, st.app_id.trim().to_string())); }
    }
    let Some((first, id)) = answers.first().cloned() else {
        return Err(format!("zip の中の EXE が、どのツールか答えませんでした: {}\n(会社の規則で EXE が止められているか、zip が欠けている可能性があります)", silent.join("、")));
    };
    if answers.iter().any(|(_, a)| *a != id) {
        let mut names: Vec<String> = answers.iter().map(|(e, a)| format!("{} ({a})", file_name(e))).collect();
        names.dedup();
        return Err(format!("zip の中に、ちがうツールの EXE が入っています: {}\n1つのツールの zip を選んでください。", names.join("、")));
    }
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)) || id.contains("..") || id.starts_with('.') {
        return Err(format!("zip の中の EXE が、使えない形の名前を答えました: {id}"));
    }
    // 同じツールの EXE がいくつかあるとき (日本語の名前の写しなど): 浅い所の、英数字の名前のもの
    let depth = |e: &Path| e.components().count();
    let exe = answers.iter().map(|(e, _)| e).min_by_key(|e| (depth(e), !file_name(e).is_ascii(), file_name(e))).cloned().unwrap_or(first);
    let root = exe.parent().unwrap().to_path_buf();
    let files = deploy::build_manifest(&root).map_err(io("zip の中身を読めません"))?;
    let out = Found { stage: std::mem::take(&mut stage.0), version: version_of(&exe), exe_name: file_name(&exe), root, app_id: id, files };
    Ok(out)
}

// ------------------------------------------------------------------ どのツールか
fn squash(t: &str) -> String {
    t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// 登録済みのどのツールか。(重ねる前の行)
pub fn match_registered(s: &Settings, found: &Found) -> Result<Tool, String> {
    let all: Vec<Tool> = swaps::base_tools(s).map_err(|e| e.to_string())?;
    let pick = |t: &Tool| if t.enabled { Ok(t.clone()) } else {
        Err(format!("この zip は「{}」({}) ですが、この PC では表示していないツールです。\n［設定］→［PCごとの表示］で、この PC に出してから、もう一度行ってください。", t.display_name, found.app_id))
    };
    if let Some(t) = all.iter().find(|t| t.app_id == found.app_id) {
        return pick(t);
    }
    if let Some(real) = found.app_id.strip_suffix(".trial") {
        return Err(format!("この zip は「試し」用です ({})。試し用は、名前も設定の置き場所も本物と別なので、入れ替えに使えません。\n本物の zip ({real}) を選んでください。", found.app_id));
    }
    // 旧版に app_id が無く、フォルダーやファイルの名前から作った app_id (app.…・exe.…) で登録されているツール
    let want = squash(&found.app_id);
    let stem = squash(Path::new(&found.exe_name).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().as_str());
    let hits: Vec<&Tool> = all.iter().filter(|t| {
        let Some(own) = t.app_id.strip_prefix("app.").or_else(|| t.app_id.strip_prefix("exe.")) else { return false };
        let inside = probe::probe_tool_folder(&t.start_command);
        [own.to_string(), t.display_name.clone(), inside.app_id, inside.display_name].iter().map(|x| squash(x)).any(|x| !x.is_empty() && (x == want || x == stem))
    }).collect();
    match hits[..] {
        [one] => pick(one),
        [] => Err(format!("この zip のツール ({}) は、この PC のランチャーに登録されていません。\n［設定］でツールを登録してから、もう一度行ってください。\n(登録されているもの: {})", found.app_id,
                          all.iter().filter(|t| t.enabled).map(|t| t.display_name.as_str()).collect::<Vec<_>>().join("、"))),
        _ => Err(format!("この zip のツール ({}) に当てはまる登録が2つ以上あります: {}", found.app_id, hits.iter().map(|t| t.display_name.as_str()).collect::<Vec<_>>().join("、"))),
    }
}

// ------------------------------------------------------------------ 置く
#[derive(Debug, Clone)]
pub struct Placed {
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub version: String,
    /// この回に置いたか (失敗したら片付ける)。前から置いてある同じ中身を使うときは偽
    pub fresh: bool,
}

impl Placed {
    pub fn undo(&self) {
        if self.fresh {
            remove_tree(&self.dir);
            for x in ["files.txt", "carry.json"] { let _ = std::fs::remove_file(beside(&self.dir, x)); }
            // 空になったときだけ消える
            if let Some(d) = self.dir.parent() { let _ = std::fs::remove_dir(d); }
        }
    }
}

/// 版のフォルダーの隣に置く控え (`<版>.files.txt` = zip の中身の一覧、`<版>.carry.json` = 引き継いだ設定の印)
fn beside(dir: &Path, kind: &str) -> PathBuf {
    dir.with_file_name(format!("{}.{kind}", file_name(dir)))
}

fn list_text(files: &[Entry]) -> String {
    files.iter().map(|e| format!("{}\t{}\t{}\n", e.size, e.sha256, e.path)).collect()
}

/// 展開したものを `app\tools\<app_id>\<版>` にする。同じ版で中身も同じなら、置いてあるものを使う。
/// 同じ版で中身が違うときは `<版>-2` … にする (置いてあるものは、動いているかもしれないので変えない)
pub fn place(p: &Placement, found: &Found) -> Result<Placed, String> {
    let text = list_text(&found.files);
    for n in 1..100 {
        let version = if n == 1 { found.version.clone() } else { format!("{}-{n}", found.version) };
        let dir = p.tool_version_dir(&found.app_id, &version);
        let exe = dir.join(&found.exe_name);
        if dir.exists() {
            if exe.is_file() && std::fs::read_to_string(beside(&dir, "files.txt")).map(|t| t == text).unwrap_or(false) {
                return Ok(Placed { dir, exe, version, fresh: false });
            }
            continue;
        }
        std::fs::create_dir_all(dir.parent().unwrap()).map_err(io("新しい版のフォルダーを作れません"))?;
        crate::write_atomic(&beside(&dir, "files.txt"), text.as_bytes()).map_err(|e| e.to_string())?;
        let placed = Placed { dir: dir.clone(), exe, version, fresh: true };
        if let Err(e) = rename(&found.root, &dir) {
            let _ = std::fs::remove_file(beside(&dir, "files.txt"));
            return Err(format!("新しい版を置けませんでした: {} ({e})", dir.display()));
        }
        if !placed.exe.is_file() {
            placed.undo();
            return Err("新しい版を置いた直後に EXE が見えなくなりました (ウイルス対策に止められた可能性があります)".into());
        }
        return Ok(placed);
    }
    Err("同じ版の名前のフォルダーが多すぎます".into())
}

// ------------------------------------------------------------------ 設定の引き継ぎ
fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(std::fs::read_to_string(p).ok()?.trim_start_matches('\u{feff}')).ok()
}

/// 新しい版の値に、いまの値を重ねる。新しい版で増えた項目は残り、版の番号などは新しい版のまま
fn overlay(new: &mut Value, old: &Value, top: bool) {
    match (new, old) {
        (Value::Object(n), Value::Object(o)) => for (k, v) in o {
            if top && NEW_WINS.contains(&k.as_str()) { continue; }
            match n.get_mut(k) {
                Some(x) => overlay(x, v, false),
                None => { n.insert(k.clone(), v.clone()); }
            }
        },
        (n, o) => *n = o.clone(),
    }
}

fn copy_missing(from: &Path, to: &Path, done: &mut Vec<String>, root: &Path) -> Result<(), String> {
    for e in std::fs::read_dir(from).map_err(io("引き継ぐ設定を読めません"))? {
        let e = e.map_err(io("引き継ぐ設定を読めません"))?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            if !SKIP_DIRS.contains(&file_name(&src).to_lowercase().as_str()) { copy_missing(&src, &dst, done, root)?; }
        } else if !dst.exists() && !file_name(&src).ends_with("-wal") && !file_name(&src).ends_with("-shm") {
            std::fs::create_dir_all(to).map_err(io("設定を引き継げません"))?;
            // DB は書きかけの分も入るように、DB の写し方で写す (だめなら、そのまま写す)
            let db = ["db", "sqlite", "sqlite3"].iter().any(|x| has_ext(&src, x));
            if !(db && crate::settings::vacuum_into(&src, &dst).is_ok()) {
                let _ = std::fs::remove_file(&dst);
                std::fs::copy(&src, &dst).map_err(|x| format!("設定を引き継げません: {}: {x}", file_name(&src)))?;
            }
            done.push(dst.strip_prefix(root).unwrap_or(&dst).to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

/// いまのフォルダーの中の、現場で直した設定を新しい版へ引き継ぐ。引き継いだファイルの名前を返す (いまのフォルダーは読むだけ)。
/// `again`: 全部の PC に広げる前にもう一度行うとき。前に引き継いだあとで、いまの側だけが変わったファイルを引き継ぎ直す
pub fn carry(old: &Path, placed: &Placed, app_id: &str, again: bool) -> Result<Vec<String>, String> {
    let new = &placed.dir;
    let mut done = Vec::new();
    if !old.is_dir() || crate::fleet::normalize(&old.to_string_lossy()) == crate::fleet::normalize(&new.to_string_lossy()) {
        return Ok(done);
    }
    let record = beside(new, "carry.json");
    let mut marks: Map<String, Value> = read_json(&record).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    if let Some(c) = CARRY.iter().find(|c| c.app_id == app_id) {
        for (rel, merge) in c.merge.iter().map(|r| (*r, true)).chain(c.take.iter().map(|r| (*r, false))) {
            let (src, dst) = (old.join(rel), new.join(rel));
            let Some(src_sha) = sha(&src) else { continue };
            let mark = marks.get(rel).and_then(Value::as_array).cloned().unwrap_or_default();
            let (was, made) = (mark.first().and_then(Value::as_str).unwrap_or("").to_string(), mark.get(1).and_then(Value::as_str).unwrap_or("").to_string());
            if was == src_sha { continue; }
            if (again || !placed.fresh) && !made.is_empty() && sha(&dst).as_deref() != Some(made.as_str()) {
                // 新しい版の側でも設定を変えている: 上書きしない
                done.push(format!("{rel} (両方で変わっているので、新しい版の設定のままにしました)"));
                continue;
            }
            std::fs::create_dir_all(dst.parent().unwrap()).map_err(io("設定を引き継げません"))?;
            let merged = merge.then(|| {
                let (o, mut n) = (read_json(&src)?, read_json(&dst)?);
                overlay(&mut n, &o, true);
                serde_json::to_vec_pretty(&n).ok()
            }).flatten();
            match merged {
                Some(b) => crate::write_atomic(&dst, &b).map_err(|e| format!("設定を引き継げません: {rel}: {e}"))?,
                None => { std::fs::copy(&src, &dst).map_err(|e| format!("設定を引き継げません: {rel}: {e}"))?; }
            }
            marks.insert(rel.into(), json!([src_sha, sha(&dst).unwrap_or_default()]));
            done.push(rel.to_string());
        }
    }
    // 配布設定・前の版がフォルダーの中に持っていたデータ: 新しい版に無いものだけ写す
    let mut dirs = vec![PathBuf::new()];
    for mid in ["tools", "modules"] {
        dirs.extend(std::fs::read_dir(old.join(mid)).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| PathBuf::from(mid).join(e.file_name())));
    }
    for d in dirs {
        for name in ["配布設定", "data"] {
            let from = old.join(&d).join(name);
            if from.is_dir() { copy_missing(&from, &new.join(&d).join(name), &mut done, new)?; }
        }
    }
    crate::write_atomic(&record, Value::Object(marks).to_string().as_bytes()).map_err(|e| e.to_string())?;
    Ok(done)
}

// ------------------------------------------------------------------ 手元の写し
/// このツールの手元の設定・DB のフォルダー (あるものだけ)
pub fn data_dirs(app_id: &str, folders: &[&Path]) -> Vec<PathBuf> {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let profile = crate::profile_dir();
    let mut names: Vec<String> = LOCAL_DIRS.iter().filter(|(id, _)| *id == app_id).flat_map(|(_, n)| n.iter().map(|x| x.to_string())).collect();
    for f in folders {
        if let Some(n) = read_json(&f.join("config").join("app.json")).and_then(|v| v.get("local_dir_name").and_then(Value::as_str).map(str::to_string)) {
            if !n.trim().is_empty() && !n.contains(['/', '\\', ':']) && n != "." && n != ".." && !names.contains(&n) { names.push(n); }
        }
    }
    let mut out = Vec::new();
    if !local.is_empty() {
        let mut bases = vec![PathBuf::from(&local)];
        // Microsoft Store の Python で動かしていたときの置き場所
        bases.extend(std::fs::read_dir(Path::new(&local).join("Packages")).into_iter().flatten().flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("PythonSoftwareFoundation.Python")).map(|e| e.path().join("LocalCache").join("Local")));
        out.extend(bases.iter().flat_map(|b| names.iter().map(move |n| b.join(n))));
    }
    if !profile.is_empty() {
        out.extend(PROFILE_DIRS.iter().filter(|(id, _)| *id == app_id).map(|(_, n)| Path::new(&profile).join(n)));
    }
    out.retain(|d| d.is_dir());
    out
}

fn copy_data(from: &Path, to: &Path) -> Result<u64, String> {
    let mut n = 0;
    std::fs::create_dir_all(to).map_err(io("写しを作れません"))?;
    for e in std::fs::read_dir(from).map_err(|e| format!("読めません: {} ({e})", from.display()))? {
        let e = e.map_err(|e| e.to_string())?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            if !SKIP_DIRS.contains(&file_name(&src).to_lowercase().as_str()) { n += copy_data(&src, &dst)?; }
        } else {
            match std::fs::copy(&src, &dst) {
                Ok(_) => n += 1,
                // 写している間に消えたもの (一時ファイル) は、無かったことにする
                Err(_) if !src.exists() => {}
                Err(x) => return Err(format!("写せません: {} ({x})", src.display())),
            }
        }
    }
    Ok(n)
}

/// 切り替える前の写し: ツールの手元の設定・DB と、ランチャーの設定DB。1つでも写せなければ失敗 (切り替えない)
pub fn backup(p: &Placement, app_id: &str, dirs: &[PathBuf]) -> Result<PathBuf, String> {
    let stamp: String = crate::now_text().chars().filter(char::is_ascii_digit).collect();
    let safe: String = app_id.chars().map(|c| if c.is_ascii_alphanumeric() || ".-_".contains(c) { c } else { '_' }).collect();
    let root = p.tool_backup_dir();
    let to = (1..100).map(|n| root.join(if n == 1 { format!("{safe}_{stamp}") } else { format!("{safe}_{stamp}-{n}") })).find(|d| !d.exists()).ok_or("写しの場所を作れません")?;
    let r = (|| -> Result<(), String> {
        std::fs::create_dir_all(&to).map_err(io("写しを作れません"))?;
        for (i, d) in dirs.iter().enumerate() {
            copy_data(d, &to.join(format!("{}_{}", i + 1, file_name(d))))?;
        }
        std::fs::write(to.join("元の場所.txt"), dirs.iter().enumerate().map(|(i, d)| format!("{}_{}\t{}\r\n", i + 1, file_name(d), d.display())).collect::<String>()).map_err(io("写しを作れません"))?;
        if p.settings_db().is_file() { backup_copy(&p.settings_db(), &to.join("launcher.db")).map_err(|e| e.to_string())?; }
        Ok(())
    })();
    if let Err(e) = r {
        remove_tree(&to);
        return Err(e);
    }
    // 自分が作った古い写しだけを減らす
    let mut old: Vec<PathBuf> = std::fs::read_dir(&root).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|d| d.is_dir() && file_name(d).strip_prefix(&format!("{safe}_")).map(|r| r.starts_with(|c: char| c.is_ascii_digit())).unwrap_or(false)).collect();
    old.sort();
    while old.len() > KEEP_BACKUPS { remove_tree(&old.remove(0)); }
    Ok(to)
}

// ------------------------------------------------------------------ 動いているか・止める・試しに起動
pub fn is_running(p: &Placement, tool: &Tool) -> bool {
    if tool.contract == Contract::V1 {
        return matches!(contract::status(&Spec::from_tool(tool)).code, Some(0) | Some(2));
    }
    let rec = runstate::read_all(&p.running_state()).remove(&tool.app_id);
    legacy::running(p, tool, rec.as_ref()).alive()
}

/// いまのツールを止める (強制はしない)。処理中で断られたら、その理由
pub fn stop_current(p: &Placement, t: &Trace, tool: &Tool) -> Result<(), String> {
    let r: Stopped = tools::stop(p, t, tool, false).map_err(|e| e.to_string())?;
    if r.stopped { return Ok(()); }
    Err(format!("「{}」を閉じられませんでした。{}\nツールの画面で作業を終わらせて閉じてから、もう一度行ってください。", tool.display_name, if r.reason.is_empty() { String::new() } else { format!("\n理由: {}", r.reason) }))
}

/// 新しい版を、この PC で使うモードで一度起動し、準備ができたら止める。ready が知らせた版を返す
pub fn try_start(p: &Placement, tool: &Tool) -> Result<String, String> {
    let spec = Spec::from_tool(tool);
    let log = legacy::tool_output_log(p, &tool.app_id);
    let (r, l) = contract::launch_with(&spec, contract::WAITS, Some(&log), &mut |_| {}).map_err(|e| format!("EXE を起動できません: {e}"))?;
    let out = match r {
        LaunchResult::Ready { version, reused: false, .. } => Ok(version),
        LaunchResult::Ready { reused: true, .. } => return Err("このツールが、ランチャーの外でもう動いています。ツールを閉じてから、もう一度行ってください。".into()),
        LaunchResult::Error { code, message } => Err(format!("{message} ({code})")),
        LaunchResult::Exited(c) => Err(format!("準備ができる前に終わりました (終了コード {})", c.map(|c| c.to_string()).unwrap_or("?".into()))),
        LaunchResult::Timeout | LaunchResult::NoWindow { .. } => Err("時間内に画面が出ませんでした".into()),
        LaunchResult::Invalid(why) => Err(format!("契約の形に合いません: {why}")),
    };
    if out.is_err() {
        contract::stop_launched(&l);
        return out;
    }
    let s = contract::stop(&spec, false);
    if s.kind != StopKind::Stopped && contract::stop(&spec, true).kind != StopKind::Stopped {
        contract::stop_launched(&l);
        return Err(format!("起動はできましたが、止められませんでした。{}", s.reason));
    }
    out
}

/// この PC に重ねる版 (まだ書かない)
pub fn pin_for(row: &Tool, found_id: &str, placed: &Placed, mode: Mode) -> Pin {
    Pin { version: placed.version.clone(), exe: placed.exe.to_string_lossy().into_owned(), mode: mode.as_str().into(),
          wire_id: if row.app_id == found_id { String::new() } else { found_id.into() }, shared: false, at: crate::now_text() }
}

/// 重ねたあとの行 (試しの起動に使う)
pub fn preview(row: &Tool, pin: &Pin) -> Tool {
    let mut w = swaps::Swap::new(row.clone());
    w.pins.push(pin.clone());
    w.effective()
}

// ------------------------------------------------------------------ 一覧・広げる
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub app_id: String,
    pub name: String,
    /// いまの版・戻る先など (一覧の2行目)
    pub detail: String,
}

fn short(v: &str) -> String {
    format!("版 {v}")
}

/// 元に戻せるツール
pub fn revertible(s: &Settings) -> Vec<Item> {
    let w = swaps::Swaps::load(s);
    s.all_tools(true).unwrap_or_default().iter().filter_map(|t| {
        let sw = w.0.get(&t.app_id)?;
        let top = sw.top()?;
        let back = sw.pins.iter().rev().nth(1).map(|p| short(&p.version)).unwrap_or_else(|| "前の版 (入れ替える前のもの)".into());
        Some(Item { app_id: t.app_id.clone(), name: t.display_name.clone(), detail: format!("いま: {}{} → 戻す先: {back}", short(&top.version), if top.shared { " (全部の PC の版)" } else { "" }) })
    }).collect()
}

/// この PC で入れ替えてあって、まだ全部の PC に広げていないツール
pub fn spreadable(s: &Settings) -> Vec<Item> {
    let w = swaps::Swaps::load(s);
    s.all_tools(true).unwrap_or_default().iter().filter_map(|t| {
        let top = w.0.get(&t.app_id)?.top().filter(|p| !p.shared)?;
        Some(Item { app_id: t.app_id.clone(), name: t.display_name.clone(), detail: format!("この PC で使っている {} ({} に入れ替え)", short(&top.version), top.at.get(..16).unwrap_or(&top.at)) })
    }).collect()
}

/// 広げてあるツール (マスタから)
pub fn spread_now(m: &master::Master) -> Vec<Item> {
    m.tools.iter().filter_map(|t| {
        let x = Spread::parse(&t.v1)?;
        Some(Item { app_id: key_of(t), name: crate::sync::label(t),
                    detail: format!("全部の PC: {} → 戻す先: {}", short(&x.version), x.before.as_ref().map(|b| short(&b.version)).unwrap_or_else(|| "前の版 (それぞれの PC の入れ替える前のもの)".into())) })
    }).collect()
}

fn key_of(t: &master::MasterTool) -> String {
    format!("#{}", t.tool_no)
}

fn backup_master(p: &Placement, path: &Path) -> Result<PathBuf, String> {
    let stamp: String = crate::now_text().chars().filter(char::is_ascii_digit).collect();
    let to = p.tool_backup_dir().join(format!("マスタ_{stamp}.sqlite3"));
    std::fs::create_dir_all(p.tool_backup_dir()).map_err(io("マスタの写しを作れません"))?;
    // マスタは読むだけで開いて写す
    let _ = std::fs::remove_file(&to);
    crate::settings::vacuum_into(path, &to).map_err(|e| format!("マスタの写しを取れませんでした ({e})"))?;
    Ok(to)
}

/// この PC で使っている版を、全部の PC に広げる (マスタの `v1` の列に書く)。利用者が確かめてから呼ぶ。
/// 新しいランチャーの PC は、次の起動でこの版になる。Python 版のランチャーの PC は、いまのまま
pub fn spread(p: &Placement, s: &Settings, master_path: &Path, app_id: &str) -> Result<String, String> {
    let w = swaps::Swaps::load(s);
    let sw = w.0.get(app_id).ok_or("この PC で入れ替えたツールではありません")?;
    let pin = sw.top().filter(|x| !x.shared).ok_or("この PC で入れ替えたツールではありません")?;
    let m = master::read(master_path).map_err(|e| format!("ツール管理マスタを読めません: {e}"))?;
    let mt = m.tools.iter().find(|t| crate::sync::local_match(t, [&sw.base]).is_some())
        .ok_or_else(|| format!("「{}」はツール管理マスタにありません。この PC だけのツールは広げられません。", sw.base.display_name))?;
    let exe = Path::new(&pin.exe);
    let wire = if pin.wire_id.is_empty() { app_id } else { &pin.wire_id };
    if !exe.is_file() {
        return Err(format!("新しい版の EXE が見えません: {}", exe.display()));
    }
    let name = exe.file_name().unwrap().to_string_lossy().into_owned();
    if !p.tool_version_dir(wire, &pin.version).join(&name).is_file() {
        return Err(format!("新しい版が、共有の app\\tools にありません: {}", exe.display()));
    }
    let backup = backup_master(p, master_path)?;
    // 試している間に、いまの側で直した設定を引き継ぎ直す
    let placed = Placed { dir: exe.parent().unwrap().to_path_buf(), exe: exe.to_path_buf(), version: pin.version.clone(), fresh: false };
    let notes = match Path::new(&sw.base.start_command).parent() {
        Some(old) => carry(old, &placed, wire, true)?,
        None => vec![],
    };
    let x = Spread { version: pin.version.clone(), exe: format!("app/tools/{wire}/{}/{name}", pin.version), wire_id: wire.to_string(), at: crate::now_text(),
                     before: Spread::parse(&mt.v1).filter(|b| b.version != pin.version).map(Box::new) };
    master_write::write_spread(master_path, mt.tool_no, &x.to_text()).map_err(|e| format!("ツール管理マスタに書けませんでした: {e}"))?;
    // この PC の版も「全部の PC の版」に改める (起動し直す前に取り消しても、この PC だけ残らないように)。
    // 書けなくても、次の起動でマスタに合わせて改まる
    let mut w2 = swaps::Swaps::load(s);
    if let Some(sw) = w2.0.get_mut(app_id).filter(|sw| sw.top().is_some_and(|t| t.version == x.version)) {
        sw.pins.last_mut().unwrap().shared = true;
        sw.join_shared();
        let _ = w2.save(s);
    }
    Ok(format!("「{}」の {} を、全部の PC に広げました。\n新しいランチャーの PC は、次にランチャーを起動したときから、この版になります。\n(いまのランチャーの PC は、変わりません){}\nマスタの写し: {}",
        sw.base.display_name, short(&pin.version), if notes.is_empty() { String::new() } else { format!("\n引き継いだ設定: {}", notes.join("、")) }, backup.display()))
}

/// 広げたのを取り消す (前に広げていた版、無ければ、それぞれの PC の入れ替える前の版に戻る)
pub fn unspread(p: &Placement, master_path: &Path, key: &str) -> Result<String, String> {
    let m = master::read(master_path).map_err(|e| format!("ツール管理マスタを読めません: {e}"))?;
    let mt = m.tools.iter().find(|t| key_of(t) == key || t.app_id == key || Spread::parse(&t.v1).map(|x| x.wire_id == key).unwrap_or(false)).ok_or("マスタに見つかりません")?;
    let x = Spread::parse(&mt.v1).ok_or("このツールは、広げてありません")?;
    let backup = backup_master(p, master_path)?;
    let text = x.before.as_ref().map(|b| b.to_text()).unwrap_or_default();
    master_write::write_spread(master_path, mt.tool_no, &text).map_err(|e| format!("ツール管理マスタに書けませんでした: {e}"))?;
    Ok(format!("「{}」を、全部の PC で {} に戻しました。\nそれぞれの PC で、次にランチャーを起動したときから戻ります。データは消えません。\nマスタの写し: {}",
        crate::sync::label(mt), x.before.as_ref().map(|b| short(&b.version)).unwrap_or_else(|| "前の版".into()), backup.display()))
}

/// この PC で使っている版の一覧 (記録・診断に出す)
pub fn summary(s: &Settings) -> BTreeMap<String, String> {
    swaps::Swaps::load(s).0.iter().filter_map(|(id, w)| w.top().map(|p| (id.clone(), p.version.clone()))).collect()
}
