//! マスタの反映: この端末の行のとおりに、バーのツール (設定DB の tools) をそろえる。
//! Python 版 `tool_master.sync` / `_apply` と同じ決まり・同じ印 (pc_settings の
//! `tool_master_hidden`・`tool_master_managed`) を使う (新旧のランチャーで同じ結果になる)。
//!
//! * 行があれば、その行のツールだけを出す (ほかは隠す)
//! * 行が無ければ、マスタのツールのうちこの端末にあるもの全部を出す (この端末だけのツールはそのまま)
//! * どちらでも、マスタから消されたツール (前にマスタから並べたもの) は消す
//! * 例外を出さない (マスタのせいでランチャーを起動しなくしない)

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::fleet::{self, normalize};
use crate::master::{self, Master, MasterPc, MasterTool};
use crate::probe;
use crate::settings::{Contract, Settings, Tool};

pub const HIDDEN_KEY: &str = "tool_master_hidden";
pub const MANAGED_KEY: &str = "tool_master_managed";
pub const MASTER_KEY: &str = "tool_master";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Off,
    Applied,
    NoRow,
    Unreachable,
    Error,
}

#[derive(Debug, Clone, Default)]
pub struct SyncResult {
    pub state: State,
    pub path: Option<PathBuf>,
    pub pc: Option<MasterPc>,
    pub shown: Vec<String>,
    pub skipped: Vec<String>,
    pub hidden: Vec<String>,
    pub removed: Vec<String>,
    pub unreachable: Vec<String>,
    pub changed: bool,
    pub problem: String,
}

impl SyncResult {
    /// ［設定］と診断に出す1行 (Python 版 describe と同じ文)
    pub fn describe(&self) -> String {
        let (login, pc) = fleet::this_pc();
        let who = format!("この端末 (ログインID {} / PC名 {})", if login.is_empty() { "?" } else { &login }, if pc.is_empty() { "?" } else { &pc });
        match self.state {
            State::Off => "使っていません (［設定］の内容で並べています)".into(),
            State::Unreachable | State::Error => format!("読めません。前に読んだ内容のまま並べています ({})", self.problem),
            State::NoRow => {
                let mut t = format!("{who} の行がありません。マスタのツールのうち、この端末にあるものを全部出しています");
                if !self.shown.is_empty() { t += &format!(": {}", self.shown.join("、")); }
                t
            }
            State::Applied => {
                let mut t = format!("{who} は管理番号 {} の行で並べています", self.pc.as_ref().map(|p| p.pc_no.to_string()).unwrap_or("?".into()));
                if !self.shown.is_empty() { t += &format!(": {}", self.shown.join("、")); }
                if !self.skipped.is_empty() { t += &format!(" (この端末に起動ファイルが無いので出していないもの: {})", self.skipped.join("、")); }
                if !self.unreachable.is_empty() { t += &format!(" (置き場所に届かないので前のまま出しているもの: {})", self.unreachable.join("、")); }
                t
            }
        }
    }
}

pub fn label(t: &MasterTool) -> String {
    if !t.name.trim().is_empty() {
        return t.name.trim().to_string();
    }
    match t.candidates().first() {
        None => format!("ツール {}", t.tool_no),
        Some(first) => {
            let p = PathBuf::from(first.replace('\\', "/"));
            p.parent().and_then(|d| d.file_name()).or(p.file_stem()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        }
    }
}

/// この端末にある起動ファイル (候補の最初のもの)。無ければ理由
pub fn resolve_start(t: &MasterTool) -> Result<String, String> {
    let mut reasons = Vec::new();
    for c in t.candidates() {
        if Path::new(&c).is_file() {
            return Ok(c);
        }
        reasons.push(format!("{c} (ありません)"));
    }
    Err(if reasons.is_empty() { "起動ファイルが書かれていません".into() } else { reasons.join(" / ") })
}

/// 起動ファイルの候補に、確かめられない (届かない) 場所があるか: UNC の共有の根が見えない
fn unreachable(t: &MasterTool) -> bool {
    t.candidates().iter().any(|c| {
        let n = c.replace('/', "\\");
        if let Some(rest) = n.strip_prefix("\\\\") {
            let parts: Vec<&str> = rest.split('\\').collect();
            if parts.len() >= 2 {
                return !Path::new(&format!("\\\\{}\\{}\\", parts[0], parts[1])).exists();
            }
        }
        false
    })
}

/// マスタのツールにあたる、この端末のツール (アプリID → 起動ファイルの順)
pub fn local_match<'a>(m: &MasterTool, tools: impl IntoIterator<Item = &'a Tool>) -> Option<&'a Tool> {
    let tools: Vec<&Tool> = tools.into_iter().collect();
    if !m.app_id.trim().is_empty() {
        if let Some(t) = tools.iter().find(|t| t.app_id == m.app_id.trim()) {
            return Some(t);
        }
    }
    let starts: BTreeSet<String> = m.candidates().iter().map(|c| normalize(c)).collect();
    tools.into_iter().find(|t| !t.start_command.is_empty() && starts.contains(&normalize(&t.start_command)))
}

fn from_start(m: &MasterTool, start: &str, before: &BTreeMap<String, Tool>) -> Tool {
    let found = probe::probe_tool_folder(start);
    let entry = Path::new(start);
    let is_exe = entry.extension().map(|e| e.eq_ignore_ascii_case("exe")).unwrap_or(false);
    let app_id = [m.app_id.trim().to_string(), found.app_id.clone()].into_iter().find(|s| !s.is_empty())
        .unwrap_or_else(|| if is_exe { probe::exe_app_id(entry) } else { probe::script_app_id(entry) });
    let (args, _) = probe::recommend_start_args(start);
    let name = [m.name.trim().to_string(), found.display_name.clone(),
                entry.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()]
        .into_iter().find(|s| !s.is_empty()).unwrap_or_else(|| entry.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let mut t = before.get(&app_id).cloned().unwrap_or_else(|| Tool::new(&app_id, &name));
    t.start_command = start.into();
    t.start_args = args;
    t.port = found.port;
    t.ui_mode = found.ui_mode;
    t
}

/// マスタのツールから、この端末のツールを作る (マスタに書いてある値はマスタを使う)
pub fn local_tool(m: &MasterTool, start: &str, before: &BTreeMap<String, Tool>) -> Tool {
    let existing = local_match(m, before.values());
    let mut t = match existing {
        Some(e) if normalize(&e.start_command) == normalize(start) => e.clone(),
        _ => from_start(m, start, before),
    };
    if !m.name.trim().is_empty() {
        t.display_name = m.name.trim().into();
    }
    if let Some(a) = &m.start_args {
        t.start_args = a.clone();
    }
    if let Some(p) = m.port {
        t.port = p;
        let declared = if p != 0 { probe::declared_port(start) } else { 0 };
        if declared != 0 && declared != p {
            t.port = declared;
        }
    }
    if !m.stop_method.trim().is_empty() {
        t.stop_method = m.stop_method.trim().into();
    }
    if let Some(ui) = &m.ui_mode {
        t.ui_mode = ui.clone();
    }
    // 新方式の欄 (マスタに書いてあるときだけ。空は旧方式のまま)
    if m.contract.trim() == "1" {
        t.contract = Contract::V1;
        t.port = 0;
        if !m.launch_mode.trim().is_empty() {
            t.launch_mode = m.launch_mode.trim().into();
        }
    } else if m.contract.trim() == "legacy" && t.contract == Contract::V1 {
        t.contract = Contract::Legacy;
        t.launch_mode.clear();
    }
    t
}

fn differs(a: &Tool, b: &Tool) -> bool {
    let mut x = a.clone();
    let mut y = b.clone();
    x.updated_at.clear();
    y.updated_at.clear();
    x != y
}

fn json_list(s: &Settings, key: &str) -> Vec<String> {
    serde_json::from_str::<Value>(&s.get_pc_setting(key).unwrap_or_default()).ok()
        .and_then(|v| v.as_array().cloned()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// Python の json.dumps(ensure_ascii=False) と同じ形 (", " で区切る)
fn py_list(ids: &[String]) -> String {
    format!("[{}]", ids.iter().map(|i| serde_json::to_string(i).unwrap()).collect::<Vec<_>>().join(", "))
}

fn set_json_list(s: &Settings, key: &str, ids: &[String]) {
    let text = if ids.is_empty() { String::new() } else { py_list(ids) };
    let _ = s.set_pc_setting(key, &text);
}

fn managed(s: &Settings, path: &Path) -> Vec<String> {
    let v: Value = serde_json::from_str(&s.get_pc_setting(MANAGED_KEY).unwrap_or_default()).unwrap_or(Value::Null);
    if v.get("path").and_then(Value::as_str) != Some(normalize(&path.to_string_lossy()).as_str()) {
        return vec![];
    }
    v.get("app_ids").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn set_managed(s: &Settings, ids: &[String], path: Option<&Path>) {
    match path {
        Some(p) if !ids.is_empty() => {
            let text = format!("{{\"path\": {}, \"app_ids\": {}}}", serde_json::to_string(&normalize(&p.to_string_lossy())).unwrap(), py_list(ids));
            let _ = s.set_pc_setting(MANAGED_KEY, &text);
        }
        _ => { let _ = s.set_pc_setting(MANAGED_KEY, ""); }
    }
}

/// マスタを読み、この端末の行のとおりにそろえる。`home` は相対の道の起点
pub fn sync(s: &Settings, home: &Path, configured: &str) -> SyncResult {
    if configured.trim().is_empty() {
        let mut changed = false;
        for id in json_list(s, HIDDEN_KEY) {
            if let Ok(Some(mut t)) = s.get(&id) {
                if !t.enabled {
                    t.enabled = true;
                    let _ = s.save(&t);
                    changed = true;
                }
            }
        }
        set_json_list(s, HIDDEN_KEY, &[]);
        set_managed(s, &[], None);
        return SyncResult { state: State::Off, changed, ..Default::default() };
    }
    let path = master::path_for(configured, home);
    if !path.is_file() {
        let state = if path.parent().map(|d| d.exists()).unwrap_or(false) { State::Error } else { State::Unreachable };
        return SyncResult { state, problem: format!("ありません: {}", path.display()), path: Some(path), ..Default::default() };
    }
    let m = match master::read(&path) {
        Ok(m) => m,
        Err(e) => return SyncResult { state: State::Error, problem: e.to_string(), path: Some(path), ..Default::default() },
    };
    let (login, pc) = fleet::this_pc();
    let row = m.row_for(&login, &pc).cloned();
    let mut r = apply(s, &m, row.as_ref());
    r.path = Some(path);
    r
}

pub fn apply(s: &Settings, m: &Master, row: Option<&MasterPc>) -> SyncResult {
    let mut res = SyncResult { state: if row.is_some() { State::Applied } else { State::NoRow }, pc: row.cloned(), ..Default::default() };
    let before: BTreeMap<String, Tool> = s.all_tools(true).unwrap_or_default().into_iter().map(|t| (t.app_id.clone(), t)).collect();
    let wanted: Vec<&MasterTool> = match row { Some(r) => m.tools_of(r), None => m.tools.iter().collect() };
    let mut shown: Vec<String> = Vec::new();
    let mut after: BTreeMap<String, Tool> = BTreeMap::new();
    let mut order = 10;
    for mt in wanted {
        let start = match resolve_start(mt) {
            Ok(st) => st,
            Err(_) => {
                let kept = if unreachable(mt) { local_match(mt, before.values()).cloned() } else { None };
                match kept.filter(|k| !k.start_command.is_empty()) {
                    None => { res.skipped.push(label(mt)); continue; }
                    Some(k) => { res.unreachable.push(label(mt)); k.start_command }
                }
            }
        };
        let mut t = local_tool(mt, &start, &before);
        if shown.contains(&t.app_id) {
            res.skipped.push(label(mt));
            continue;
        }
        t.enabled = true;
        t.order_no = order;
        order += 10;
        shown.push(t.app_id.clone());
        res.shown.push(t.display_name.clone());
        after.insert(t.app_id.clone(), t);
    }
    let in_master: BTreeSet<String> = before.values().filter(|t| m.tools.iter().any(|mt| local_match(mt, [*t]).is_some()))
        .map(|t| t.app_id.clone()).chain(shown.iter().cloned()).collect();
    let removed: Vec<String> = managed(s, &m.path).into_iter().filter(|a| before.contains_key(a) && !in_master.contains(a)).collect();
    for a in &removed {
        let _ = s.delete(a);
        res.removed.push(before[a].display_name.clone());
        res.changed = true;
    }
    let keep: Vec<String> = in_master.iter().filter(|a| before.contains_key(*a) || after.contains_key(*a)).cloned().collect();
    set_managed(s, &keep, Some(&m.path));
    let mut hidden: BTreeSet<String> = json_list(s, HIDDEN_KEY).into_iter()
        .filter(|a| before.contains_key(a) && !shown.contains(a) && !removed.contains(a)).collect();
    if row.is_some() {
        for (a, t) in &before {
            if after.contains_key(a) || removed.contains(a) {
                continue;
            }
            if t.enabled {
                hidden.insert(a.clone());
                let mut h = t.clone();
                h.enabled = false;
                after.insert(a.clone(), h);
            }
        }
    } else {
        for a in &hidden {
            if !before[a].enabled {
                let mut h = before[a].clone();
                h.enabled = true;
                after.insert(a.clone(), h);
            }
        }
        hidden.clear();
    }
    for (a, t) in &after {
        if before.get(a).map(|o| differs(o, t)).unwrap_or(true) {
            let _ = s.save(t);
            res.changed = true;
        }
    }
    let hidden_v: Vec<String> = hidden.iter().cloned().collect();
    set_json_list(s, HIDDEN_KEY, &hidden_v);
    res.hidden = hidden_v.iter().filter_map(|a| before.get(a).map(|t| t.display_name.clone())).collect();
    res
}
