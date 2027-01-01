//! この PC だけのツールの入れ替え (マスタを変えずに、この PC だけ新しい版・新しい方式にする) の記録と重ね方。
//!
//! * 設定DB の `pc_settings` の `tool_swaps` に、ツールごとに「元の行 (`base`)」と「重ねる版 (`pins`。最後がいまの版)」を持つ。
//!   マスタの反映 (`sync`) は元の行をマスタにそろえてから、その上に版を重ねる (マスタの内容で消えない)
//! * 戻すときは、最後の版を外す。前の版があればその版、無ければ元の行 (前の版・前の方式) になる。データには触らない
//! * 全部の PC に広げた版は、マスタの `v1` の列 (Python 版は読まない・消さない) にある。各 PC の版の記録に「共有」の印で積む。
//!   その PC だけ戻したときは `hold` に版を書き、同じ版を重ね直さない
//! * Python 版のランチャーに戻すときは、元の行に直してから渡す (Python 版は旧方式の行だけを読む)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::contract::{self, Mode};
use crate::deploy::compare_versions;
use crate::fleet::normalize;
use crate::settings::{Contract, Settings, Tool};
use crate::Result;

pub const KEY: &str = "tool_swaps";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pin {
    pub version: String,
    /// 新しい版の EXE (この PC から見た道)
    pub exe: String,
    /// `desktop` / `browser`
    pub mode: String,
    /// 契約でやりとりする app_id (登録の app_id と違うとき。同じなら空)
    pub wire_id: String,
    /// 全部の PC に広げた版か (マスタの `v1`)。この PC だけの版なら偽
    pub shared: bool,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Swap {
    /// 重ねる前の行 (前の版・前の方式)
    pub base: Tool,
    pub pins: Vec<Pin>,
    /// この PC では使わないと決めた、広げた版
    pub hold: String,
}

/// 全部の PC に広げた版 (マスタの tools 表の `v1` の列。JSON)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spread {
    pub version: String,
    /// ランチャーのフォルダー (ホーム) からの道
    pub exe: String,
    pub wire_id: String,
    pub at: String,
    /// その前に広げていた版 (取り消すと、これに戻る)
    pub before: Option<Box<Spread>>,
}

impl Spread {
    pub fn parse(text: &str) -> Option<Self> {
        Self::from_json(&serde_json::from_str(text.trim()).ok()?)
    }
    fn from_json(v: &Value) -> Option<Self> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let out = Self { version: s("version"), exe: s("exe"), wire_id: s("app_id"), at: s("at"),
                         before: v.get("before").and_then(Self::from_json).map(Box::new) };
        (!out.version.is_empty() && !out.exe.is_empty()).then_some(out)
    }
    fn to_json(&self) -> Value {
        json!({"version": self.version, "exe": self.exe, "app_id": self.wire_id, "at": self.at,
               "before": self.before.as_ref().map(|b| b.to_json())})
    }
    pub fn to_text(&self) -> String {
        self.to_json().to_string()
    }
    /// この PC から見た EXE の道
    pub fn exe_path(&self, home: &Path) -> PathBuf {
        self.exe.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".." && *p != ".").fold(home.to_path_buf(), |d, p| d.join(p))
    }
}

fn tool_json(t: &Tool) -> Value {
    json!({
        "app_id": t.app_id, "display_name": t.display_name, "order_no": t.order_no, "repository": t.repository,
        "start_command": t.start_command, "start_args": t.start_args, "stop_command": t.stop_command, "work_dir": t.work_dir,
        "port": t.port, "health_path": t.health_path, "health_url_override": t.health_url_override, "stop_method": t.stop_method,
        "enabled": t.enabled, "ui_mode": t.ui_mode, "contract": t.contract.as_str(), "launch_mode": t.launch_mode,
        "desktop_path": t.desktop_path, "browser_path": t.browser_path, "contract_app_id": t.contract_app_id,
    })
}

fn tool_from(v: &Value) -> Tool {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
    Tool {
        app_id: s("app_id"), display_name: s("display_name"), order_no: n("order_no"), repository: s("repository"),
        start_command: s("start_command"), start_args: s("start_args"), stop_command: s("stop_command"), work_dir: s("work_dir"),
        port: n("port"), health_path: s("health_path"), health_url_override: s("health_url_override"), stop_method: s("stop_method"),
        enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(true), updated_at: String::new(), ui_mode: s("ui_mode"),
        contract: Contract::parse(&s("contract")), launch_mode: s("launch_mode"), desktop_path: s("desktop_path"),
        browser_path: s("browser_path"), contract_app_id: s("contract_app_id"),
    }
}

impl Swap {
    pub fn new(base: Tool) -> Self {
        Self { base, pins: vec![], hold: String::new() }
    }
    pub fn top(&self) -> Option<&Pin> {
        self.pins.last()
    }
    /// いま使う行: 元の行に、いちばん新しい版を重ねる
    pub fn effective(&self) -> Tool {
        let mut t = self.base.clone();
        if let Some(p) = self.top() {
            t.start_command = p.exe.clone();
            t.start_args.clear();
            t.desktop_path.clear();
            t.browser_path.clear();
            t.contract = Contract::V1;
            t.port = 0;
            t.launch_mode = p.mode.clone();
            t.contract_app_id = p.wire_id.clone();
        }
        t
    }
    /// 設定DB の行から、重ねる前の行を取り出す。行が重ねた版でなければ (Python 版・設定画面が書いた)、その行が元の行
    fn without_pins(&self, row: &Tool) -> Tool {
        let start = normalize(&row.start_command);
        if self.pins.iter().any(|p| normalize(&p.exe) == start) {
            return Tool { display_name: row.display_name.clone(), order_no: row.order_no, enabled: row.enabled, ..self.base.clone() };
        }
        row.clone()
    }
    /// 広げた版 (マスタ) に合わせて積み直す
    pub fn settle(&mut self, spread: Option<&Spread>, home: &Path, mode: Option<Mode>) {
        let newer = |p: &Pin, v: &str| compare_versions(&p.version, v).is_gt();
        while let Some(top) = self.pins.last() {
            let stale = top.shared && match spread { None => true, Some(s) => top.version != s.version && newer(top, &s.version) };
            if !stale { break; }
            self.pins.pop();
        }
        let Some(s) = spread else { self.hold.clear(); return };
        let at_top = self.top().map(|p| p.version == s.version).unwrap_or(false);
        if self.hold == s.version {
            if at_top { self.pins.pop(); }
            return;
        }
        self.hold.clear();
        // 窓だけのツールで WebView2 が無い PC では、広げた版を使わない (前の版のまま)
        let Some(mode) = mode else { if at_top { self.pins.pop(); } return };
        let pin = Pin { version: s.version.clone(), exe: s.exe_path(home).to_string_lossy().into_owned(), mode: mode.as_str().into(),
                        wire_id: s.wire_id.clone(), shared: true, at: s.at.clone() };
        if at_top {
            let keep = self.top().map(|p| p.at.clone()).unwrap_or_default();
            *self.pins.last_mut().unwrap() = Pin { at: keep, ..pin };
        } else if self.top().map(|p| !newer(p, &s.version)).unwrap_or(true) {
            self.pins.push(pin);
        }
        self.join_shared();
    }
    /// いまの版が「全部の PC の版」なら、下に積んである、先に試した版も同じ扱いにする。
    /// 広げたのを取り消したとき、試した PC だけが、先に試した版に残らないように (全部の PC が入れ替える前に戻る)
    pub fn join_shared(&mut self) {
        if self.top().is_some_and(|p| p.shared) {
            self.pins.iter_mut().for_each(|p| p.shared = true);
        }
    }
}

/// この PC で使うモード。WebView2 が無ければブラウザ版。窓だけのツールで WebView2 が無ければ None (使えない)
pub fn mode_for(app_id: &str, base: &Tool, webview2: bool) -> Option<Mode> {
    if contract::desktop_only(app_id) {
        return webview2.then_some(Mode::Desktop);
    }
    let wants_browser = base.contract == Contract::V1 && Mode::parse(&base.launch_mode) == Mode::Browser;
    Some(if webview2 && !wants_browser { Mode::Desktop } else { Mode::Browser })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Swaps(pub BTreeMap<String, Swap>);

impl Swaps {
    pub fn load(s: &Settings) -> Self {
        let v: Value = serde_json::from_str(&s.get_pc_setting(KEY).unwrap_or_default()).unwrap_or(Value::Null);
        let mut out = BTreeMap::new();
        for (id, v) in v.as_object().unwrap_or(&Map::new()) {
            let t = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let pins = v.get("pins").and_then(Value::as_array).map(|a| a.iter().map(|p| Pin {
                version: t(p, "version"), exe: t(p, "exe"), mode: t(p, "mode"), wire_id: t(p, "wire_id"),
                shared: p.get("shared").and_then(Value::as_bool).unwrap_or(false), at: t(p, "at"),
            }).filter(|p| !p.exe.is_empty()).collect()).unwrap_or_default();
            out.insert(id.clone(), Swap { base: tool_from(v.get("base").unwrap_or(&Value::Null)), pins, hold: t(v, "hold") });
        }
        Self(out)
    }

    /// 書く。入れ替えの無いもの (版も「使わない」印も無い) は残さない
    pub fn save(&self, s: &Settings) -> Result<()> {
        let map: Map<String, Value> = self.0.iter().filter(|(_, w)| !w.pins.is_empty() || !w.hold.is_empty()).map(|(id, w)| (id.clone(), json!({
            "base": tool_json(&w.base), "hold": w.hold,
            "pins": w.pins.iter().map(|p| json!({"version": p.version, "exe": p.exe, "mode": p.mode, "wire_id": p.wire_id, "shared": p.shared, "at": p.at})).collect::<Vec<_>>(),
        }))).collect();
        let text = if map.is_empty() { String::new() } else { Value::Object(map).to_string() };
        if text != s.get_pc_setting(KEY)? {
            s.set_pc_setting(KEY, &text)?;
        }
        Ok(())
    }

    pub fn without_pins(&self, row: &Tool) -> Tool {
        self.0.get(&row.app_id).map(|w| w.without_pins(row)).unwrap_or_else(|| row.clone())
    }
}

/// 設定画面・配布先フォルダが使う、重ねる前の行 (マスタや配布先に、この PC だけの版を書き込まないため)
pub fn base_tools(s: &Settings) -> Result<Vec<Tool>> {
    let w = Swaps::load(s);
    Ok(s.all_tools(true)?.iter().map(|t| w.without_pins(t)).collect())
}

/// 全部の行を、重ねる前の行に直す (Python 版に戻すとき・配布先で置き換える前)。版の記録は残す
pub fn restore_bases(s: &Settings) -> Result<()> {
    let w = Swaps::load(s);
    for t in s.all_tools(true)? {
        let b = w.without_pins(&t);
        if w.0.contains_key(&t.app_id) && (b.start_command != t.start_command || b.contract != t.contract) {
            s.save(&b)?;
        }
    }
    Ok(())
}

/// 記録してある版を、行に重ね直す (マスタを使わない・読めないとき、設定を書いたあと)。変えたら真
pub fn reapply(s: &Settings) -> Result<bool> {
    let mut w = Swaps::load(s);
    let mut changed = false;
    for row in s.all_tools(true)? {
        let Some(sw) = w.0.get_mut(&row.app_id) else { continue };
        sw.base = sw.without_pins(&row);
        let t = Tool { updated_at: row.updated_at.clone(), ..sw.effective() };
        if t != row {
            s.save(&t)?;
            changed = true;
        }
    }
    w.save(s)?;
    Ok(changed)
}

/// この PC だけの版を重ねる
pub fn add_pin(s: &Settings, app_id: &str, pin: Pin) -> Result<Tool> {
    let mut w = Swaps::load(s);
    let row = s.get(app_id)?.ok_or_else(|| crate::Error::Invalid(format!("登録にありません: {app_id}")))?;
    let sw = w.0.entry(app_id.to_string()).or_insert_with(|| Swap::new(row.clone()));
    sw.base = sw.without_pins(&row);
    sw.pins.retain(|p| p.version != pin.version);
    if sw.hold == pin.version { sw.hold.clear(); }
    sw.pins.push(pin);
    let t = sw.effective();
    // 記録を先に書く (途中で止まっても、次の起動で重ね直される側に倒す)
    w.save(s)?;
    s.save(&t)?;
    Ok(t)
}

/// いちばん新しい版を外して、前の版 (無ければ元の行) に戻す。(外した版, 戻したあとの行)
pub fn pop_pin(s: &Settings, app_id: &str, spread: Option<&Spread>) -> Result<(Pin, Tool)> {
    let none = || crate::Error::Invalid(format!("この PC で入れ替えたものではありません: {app_id}"));
    let mut w = Swaps::load(s);
    let row = s.get(app_id)?.ok_or_else(none)?;
    let sw = w.0.get_mut(app_id).ok_or_else(none)?;
    sw.base = sw.without_pins(&row);
    let gone = sw.pins.pop().ok_or_else(none)?;
    // 前の版の EXE が無くなっていれば、さらに前へ
    while sw.top().map(|p| !Path::new(&p.exe).is_file()).unwrap_or(false) {
        sw.pins.pop();
    }
    // 広げた版を、この PC では使わないと覚える (続けてもう1つ前に戻しても、忘れない)
    match spread {
        Some(x) if gone.version == x.version => sw.hold = x.version.clone(),
        None if gone.shared && sw.hold.is_empty() => sw.hold = gone.version.clone(),
        _ => {}
    }
    let t = sw.effective();
    s.save(&t)?;
    w.save(s)?;
    Ok((gone, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy() -> Tool {
        Tool { start_command: r"\\sv\share\tool\Start.vbs".into(), port: 8740, start_args: "--no-browser".into(), ..Tool::new("nlm.x", "道具") }
    }
    fn pin(v: &str) -> Pin {
        Pin { version: v.into(), exe: format!(r"\\sv\share\launcher\app\tools\nlm.x\{v}\X.exe"), mode: "desktop".into(), at: "t".into(), ..Default::default() }
    }
    fn spread(v: &str) -> Spread {
        Spread { version: v.into(), exe: format!("app/tools/nlm.x/{v}/X.exe"), ..Default::default() }
    }

    #[test]
    fn 重ねる_戻す_前の版へ戻る() {
        let d = tempfile::tempdir().unwrap();
        let s = Settings::open(&d.path().join("launcher.db")).unwrap();
        s.save(&legacy()).unwrap();
        let v1 = d.path().join("v1.exe");
        std::fs::write(&v1, b"x").unwrap();
        let t = add_pin(&s, "nlm.x", Pin { exe: v1.to_string_lossy().into(), ..pin("1.0.0") }).unwrap();
        assert_eq!((t.contract, t.port, t.start_args.as_str()), (Contract::V1, 0, ""));
        add_pin(&s, "nlm.x", pin("2.0.0")).unwrap();
        // 設定画面には、重ねる前の行を見せる
        assert_eq!(base_tools(&s).unwrap()[0].start_command, legacy().start_command);
        let (gone, t) = pop_pin(&s, "nlm.x", None).unwrap();
        assert_eq!((gone.version.as_str(), t.start_command.as_str()), ("2.0.0", v1.to_str().unwrap()));
        let (_, t) = pop_pin(&s, "nlm.x", None).unwrap();
        assert_eq!((t.start_command.as_str(), t.port, t.contract), (legacy().start_command.as_str(), 8740, Contract::Legacy));
        assert_eq!(s.get_pc_setting(KEY).unwrap(), "");
        assert!(pop_pin(&s, "nlm.x", None).is_err());
    }

    #[test]
    fn 旧版に渡す行は元の行_また重ねられる() {
        let d = tempfile::tempdir().unwrap();
        let s = Settings::open(&d.path().join("launcher.db")).unwrap();
        s.save(&legacy()).unwrap();
        add_pin(&s, "nlm.x", pin("2.0.0")).unwrap();
        restore_bases(&s).unwrap();
        let mut row = s.get("nlm.x").unwrap().unwrap();
        assert_eq!((row.contract, row.port), (Contract::Legacy, 8740));
        // Python 版が旧方式の行を変えた → それが新しい元の行
        row.start_command = r"D:\tool\Start.vbs".into();
        s.save(&row).unwrap();
        assert!(reapply(&s).unwrap());
        assert!(!reapply(&s).unwrap());
        assert_eq!(s.get("nlm.x").unwrap().unwrap().contract, Contract::V1);
        assert_eq!(base_tools(&s).unwrap()[0].start_command, r"D:\tool\Start.vbs");
    }

    #[test]
    fn 広げた版の積み方() {
        let home = Path::new("/home");
        let desk = Some(Mode::Desktop);
        let mut w = Swap::new(legacy());
        w.settle(Some(&spread("1.0.0")), home, desk);
        w.settle(Some(&spread("1.0.0")), home, desk);
        assert_eq!(w.pins.len(), 1);
        w.settle(Some(&spread("2.0.0")), home, desk);
        assert_eq!(w.pins.iter().map(|p| p.version.as_str()).collect::<Vec<_>>(), ["1.0.0", "2.0.0"]);
        // 取り消して 1.0.0 に戻した
        w.settle(Some(&spread("1.0.0")), home, desk);
        assert_eq!(w.top().unwrap().version, "1.0.0");
        // 全部取り消した
        w.settle(None, home, desk);
        assert!(w.pins.is_empty());
        // この PC だけ新しい版を試している間は、古い広げた版で消さない
        w.pins.push(pin("3.0.0"));
        w.settle(Some(&spread("2.0.0")), home, desk);
        assert_eq!(w.top().unwrap().version, "3.0.0");
        // 試した版が広がったら、共有の版になる。取り消せば元に戻る
        w.settle(Some(&spread("3.0.0")), home, desk);
        assert!(w.top().unwrap().shared);
        w.settle(None, home, desk);
        assert!(w.pins.is_empty());
        // この PC で2回試してから広げた: 取り消せば、1回目に試した版ではなく、入れ替える前に戻る
        w.pins = vec![pin("3.0.0"), pin("3.0.1")];
        w.settle(Some(&spread("3.0.1")), home, desk);
        assert_eq!(w.pins.len(), 2);
        w.settle(None, home, desk);
        assert!(w.pins.is_empty());
        // この PC では使わない
        w.hold = "3.0.0".into();
        w.settle(Some(&spread("3.0.0")), home, desk);
        assert!(w.pins.is_empty());
        w.settle(Some(&spread("3.0.1")), home, desk);
        assert_eq!((w.top().unwrap().version.as_str(), w.hold.as_str()), ("3.0.1", ""));
        // 窓だけのツールで WebView2 が無い
        let mut w = Swap::new(legacy());
        w.settle(Some(&spread("1.0.0")), home, None);
        assert!(w.pins.is_empty());
    }

    #[test]
    fn この_pc_のモード() {
        let t = legacy();
        assert_eq!(mode_for("nlm.x", &t, true), Some(Mode::Desktop));
        assert_eq!(mode_for("nlm.x", &t, false), Some(Mode::Browser));
        assert_eq!(mode_for("photo-cleaner", &t, false), None);
        let b = Tool { contract: Contract::V1, launch_mode: "browser".into(), ..t };
        assert_eq!(mode_for("nlm.x", &b, true), Some(Mode::Browser));
    }

    #[test]
    fn 広げた版の書き方() {
        let s = Spread { version: "2".into(), exe: "app/tools/a/2/A.exe".into(), before: Some(Box::new(spread("1"))), ..Default::default() };
        assert_eq!(Spread::parse(&s.to_text()).unwrap(), s);
        assert_eq!(Spread { exe: r"app\..\..\x.exe".into(), ..s }.exe_path(Path::new("/h")), Path::new("/h/app/x.exe"));
        assert!(Spread::parse("").is_none());
    }
}
