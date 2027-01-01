//! 設定画面のつなぎ。読み込み・ツールの詳しい設定・PC × ツールの表・保存。
//! 保存の決まりは Python 版 (settings_dialog.py の save と tool_master.write_catalog) と同じ:
//! * ［保存］まで何も書かない。［キャンセル］で全部元に戻る (× で消した行・消すツールも)
//! * マスタを使うときは、ツールの一覧と PC の行を 1回でマスタに書き、この端末に反映する
//! * 登録済みのツールは旧方式のまま。新方式に変えるのは、利用者が選んだときだけ

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use launcher::distribution::{self, PasswordState};
use launcher::master::{self, MasterPc, MasterTool};
use launcher::settings::{Contract, Tool};
use launcher::trace::{self, Event};
use launcher::{fleet, master_write, probe, swaps, sync, toolswap};
use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::app::{self, message, Shared, NAME};
use crate::{native, sample, ChangePasswordWindow, Mark, MatrixTool, PcRow, ReportRow, SettingsWindow, ToolDetail, ToolItem, UpdateStatusWindow};

pub const POSITION_KEYS: [&str; 7] = ["center", "top_left", "top_center", "top_right", "bottom_left", "bottom_center", "bottom_right"];
pub const STOP_METHODS: [&str; 5] = ["auto", "stop_bat", "shutdown_api", "close_window", "pid"];
pub const UI_MODES: [&str; 3] = ["", "browser", "app"];

/// 設定画面で直している1つのツール
#[derive(Debug, Clone)]
pub struct Entry {
    pub tool: Tool,
    /// マスタのツールの番号 (0 = まだマスタに無い)
    pub tool_no: i64,
    pub master: Option<MasterTool>,
    pub delete: bool,
    /// マスタに書く起動ファイル (; 区切り)
    pub start_text: String,
}

pub struct Ctl {
    pub app: Shared,
    pub w: SettingsWindow,
    pub entries: Vec<Entry>,
    pub selected: usize,
    pub pcs: Vec<(MasterPc, bool)>, // (行, 消した)
    pub known_tools: Vec<i64>,
    pub master_before: String,
    pub master: Option<master::Master>,
    /// この PC だけの版・広げた版を使っているツール (app_id → 版)
    pub versions: std::collections::BTreeMap<String, String>,
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<RefCell<Ctl>>>> = RefCell::new(None);
}

pub fn current() -> Option<SettingsWindow> {
    CURRENT.with(|c| c.borrow().as_ref().map(|c| c.borrow().w.clone_strong()))
}

fn ss(t: &str) -> SharedString {
    t.into()
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn entry_kind(start: &str) -> String {
    let p = Path::new(start.trim().trim_matches('"'));
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name.is_empty() { "起動ファイル未設定".into() } else if name.to_lowercase().ends_with(".exe") { "exe".into() } else { name }
}

fn present(e: &Entry) -> bool {
    if let Some(m) = &e.master {
        return sync::resolve_start(m).is_ok();
    }
    Path::new(e.tool.start_command.trim().trim_matches('"')).is_file()
}

pub fn open(app: &Shared) {
    let Ok(w) = SettingsWindow::new() else { return };
    let ctl = Rc::new(RefCell::new(Ctl { app: app.clone(), w: w.clone_strong(), entries: vec![], selected: 0, pcs: vec![], known_tools: vec![], master_before: String::new(), master: None, versions: Default::default() }));
    load(&ctl);
    wire(&ctl);
    CURRENT.with(|c| *c.borrow_mut() = Some(ctl.clone()));
    app.borrow_mut().settings_open = true;
    // 置き方: 設定画面はバーの子の窓 (いつもバーより上)。バーは作業領域のいちばん下へ寄せ、設定画面はその上に収める
    let (ax, ay, aw, ah) = crate::screen::work_area();
    let scale = w.window().scale_factor();
    let bar_h = app.borrow().bar.upgrade().map(|b| native::outer_height(b.window())).unwrap_or(90);
    if let Some(bar) = app.borrow().bar.upgrade() {
        bar.window().set_position(slint::PhysicalPosition::new(ax, ay + ah - bar_h));
    }
    let width = ((1340.0 * scale) as i32).min(aw - 20);
    let height = ((650.0 * scale) as i32).min(ah - bar_h - 40);
    w.window().set_size(slint::PhysicalSize::new(width as u32, height.max((520.0 * scale) as i32).min(ah - bar_h - 8) as u32));
    w.window().set_position(slint::PhysicalPosition::new(ax + (aw - width) / 2, ay + 4));
    let _ = w.show();
    if let Some(bar) = app.borrow().bar.upgrade() { native::set_owner(w.window(), bar.window()); }
    w.window().on_close_requested({ let ctl = ctl.clone(); move || { cancel(&ctl); slint::CloseRequestResponse::KeepWindowShown } });
}

fn load(ctl: &Rc<RefCell<Ctl>>) {
    let mut c = ctl.borrow_mut();
    let a = c.app.borrow();
    let s = a.settings();
    let master_text = a.master_text();
    let master_path = a.master_path();
    let trial = a.trial;
    let p = a.p.clone();
    let pc_setting = |k: &str| s.as_ref().and_then(|s| s.get_pc_setting(k).ok()).unwrap_or_default();
    // この PC だけの版を重ねる前の行 (マスタや配布先に、この PC だけの版を書き込まないため)
    let local: Vec<Tool> = s.as_ref().and_then(|s| swaps::base_tools(s).ok()).unwrap_or_default();
    let last_sync = a.last_sync.describe();
    let versions = s.as_ref().map(toolswap::summary).unwrap_or_default();
    drop(a);
    c.master_before = master_text.clone();
    c.versions = versions;
    c.master = master_path.as_ref().filter(|m| m.is_file()).and_then(|m| master::read(m).ok());
    // ツールの一覧: マスタを使うならマスタの並び、使わないならこの端末の並び
    let mut entries = Vec::new();
    if let Some(m) = c.master.clone() {
        for mt in &m.tools {
            let lt = sync::local_match(mt, local.iter()).cloned().unwrap_or_else(|| {
                let mut t = Tool::new(&mt.app_id, &sync::label(mt));
                t.start_command = sync::resolve_start(mt).unwrap_or_default();
                t
            });
            let mut tool = lt.clone();
            if mt.contract == "1" { tool.contract = Contract::V1; tool.launch_mode = mt.launch_mode.clone(); }
            entries.push(Entry { tool, tool_no: mt.tool_no, master: Some(mt.clone()), delete: false, start_text: mt.start_command.clone() });
        }
        c.known_tools = m.tools.iter().map(|t| t.tool_no).collect();
        let (login, pc) = fleet::this_pc();
        let me = m.row_for(&login, &pc).map(|r| r.pc_no);
        let mut rows: Vec<(MasterPc, bool)> = m.pcs.iter().map(|r| (r.clone(), false)).collect();
        rows.sort_by_key(|(r, _)| (Some(r.pc_no) != me, r.pc_no));
        c.pcs = rows;
    } else {
        let mut l = local.clone();
        l.sort_by_key(|t| (t.order_no, t.display_name.clone()));
        for t in l {
            let start = t.start_command.clone();
            entries.push(Entry { tool: t, tool_no: 0, master: None, delete: false, start_text: start });
        }
    }
    c.entries = entries;
    let w = c.w.clone_strong();
    w.set_window_title(format!("{NAME} v{} - 設定{}", app::VERSION, if trial { "  【試し・写し】" } else { "" }).into());
    w.set_has_master(c.master.is_some());
    w.set_master_changed(false);
    w.set_tools_intro(if c.master.is_some() { ss("全PCで同じツールの一覧です (ツール管理マスタに書きます)。どのPCに出すかは［PCごとの表示］で決めます。一覧で選ぶと右に詳しい設定が出ます。") }
        else if master_path.is_some() { ss(&format!("ツール管理マスタを読めません ({})。この端末のツールを出しています。", master_path.unwrap().display())) }
        else { ss("この端末のバーに出すツールです。一覧で選ぶと右に詳しい設定が出ます。") });
    w.set_master_path(master_text.into());
    w.set_master_note(if trial { ss("【試し】写しのマスタです。本物のマスタには書きません") } else { ss("全 PC で共有 ・ 空欄のとき: 使いません (［設定］の内容で並べます)") });
    w.set_footer(format!("ツール管理マスタ: {}\n{}", if c.master.is_some() { c.master.as_ref().unwrap().path.display().to_string() } else { "使っていません".into() }, last_sync).into());
    w.set_positions(model(sample::POSITIONS.iter().map(|x| ss(x)).collect()));
    let dist = distribution::load_settings(&p.distribution_settings()).unwrap_or_default();
    let idle = { let v = pc_setting("bar_position_idle"); if v.is_empty() { if dist.bar_position_idle.is_empty() { "center".into() } else { dist.bar_position_idle.clone() } } else { v } };
    let active = { let v = pc_setting("bar_position_active"); if v.is_empty() { if dist.bar_position_active.is_empty() { "bottom_left".into() } else { dist.bar_position_active.clone() } } else { v } };
    w.set_idle_position(POSITION_KEYS.iter().position(|k| *k == idle).unwrap_or(0) as i32);
    w.set_active_position(POSITION_KEYS.iter().position(|k| *k == active).unwrap_or(4) as i32);
    w.set_select_over(pc_setting("bar_select_over").trim().parse().unwrap_or(app::DEFAULT_SELECT_OVER));
    w.set_pc_mode(pc_setting("pc_mode").into());
    w.set_log_dir(pc_setting("log_dir").into());
    let tr = c.app.borrow().trace.clone();
    w.set_log_dest(format!("{}", tr.dir.display()).into());
    w.set_dist_state(distribution::state_text(&p.distribution_settings()).into());
    w.set_dist_folder(p.distribution_dir().display().to_string().into());
    let st = distribution::password_state(&p.password_file());
    w.set_password_state(match &st { PasswordState::Default => ss("既定のパスワードのままです"), PasswordState::Custom => ss("変えてあります"), PasswordState::Broken(why) => ss(&format!("password.json が壊れています ({why})")) });
    w.set_password_default(matches!(st, PasswordState::Default));
    drop(c);
    render(ctl);
}

/// 画面の一覧・詳しい設定・表・印を描き直す
fn render(ctl: &Rc<RefCell<Ctl>>) {
    let c = ctl.borrow();
    let w = &c.w;
    let marks = c.master.as_ref().and_then(|m| fleet::under_maintenance(&m.path).ok()).unwrap_or_default();
    let blocked_of = |e: &Entry| -> Option<String> {
        marks.iter().find(|(k, m)| k.as_str() != fleet::LAUNCHER_MARK && (k.as_str() == e.tool.app_id || (!m.start_command.is_empty() && fleet::normalize(&m.start_command) == fleet::normalize(&e.start_text))))
            .map(|(_, m)| format!("更新中 ({} から・{})", m.started_at.get(..16).unwrap_or(&m.started_at), m.started_by))
    };
    let items: Vec<ToolItem> = c.entries.iter().map(|e| ToolItem {
        name: (if e.tool.display_name.is_empty() { &e.tool.app_id } else { &e.tool.display_name }).clone().into(),
        app_id: e.tool.app_id.clone().into(), entry: entry_kind(&e.tool.start_command).into(), present: present(e), deleted: e.delete, blocked: blocked_of(e).is_some(),
    }).collect();
    w.set_tools(model(items));
    w.set_selected(c.selected as i32);
    if let Some(e) = c.entries.get(c.selected) {
        let t = &e.tool;
        let here = present(e);
        let pcs_text = c.master.as_ref().map(|m| {
            let names: Vec<String> = c.pcs.iter().filter(|(r, d)| !d && r.tool_nos.contains(&e.tool_no) && e.tool_no != 0)
                .map(|(r, _)| format!("{} ({} / {})", r.pc_no, r.login_id, r.pc_name)).collect();
            let _ = m;
            format!("出すPC: {}\n(行の無い PC には、その PC にあるツールを全部出します。変えるときは［PCごとの表示］で)", if names.is_empty() { "なし".into() } else { names.join("、") })
        }).unwrap_or_default();
        let blocked = blocked_of(e);
        let (args_note, hint) = if t.contract == Contract::V1 {
            ("新方式では、ポートと起動引数は要りません (ランチャーが決まった引数で起動し、ツールが知らせる URL を確かめて開きます)".to_string(), String::new())
        } else {
            let mut hints = Vec::new();
            if t.stop_method == "auto" || t.stop_method.is_empty() {
                hints.push("ヒント: 停止方法は「自動」のままで大丈夫です (［ツール停止］で、ツールに付いている stop.bat を実行して止めます。保存していないものがあればツールが理由を出すので、強制終了するかを選べます)".to_string());
            }
            let declared = probe::declared_port(&t.start_command);
            if declared != 0 && declared != t.port {
                hints.push(format!("ヒント: ツールの設定のポートは {declared} です"));
            }
            (String::new(), hints.join("\n"))
        };
        let hint = match c.versions.get(&t.app_id) {
            Some(v) => format!("この PC では、新しい版 {v} を使っています (「ツールを元に戻す.bat」で戻せます)。ここの設定は、戻したときに使う前の版のものです{}{hint}", if hint.is_empty() { "" } else { "\n" }),
            None => hint,
        };
        w.set_detail(ToolDetail {
            name: t.display_name.clone().into(), app_id: t.app_id.clone().into(), enabled: t.enabled, delete: e.delete,
            start_command: e.start_text.clone().into(),
            place: if here { ss("この端末にあります") } else { ss("この端末にはありません (ほかの PC にだけあるツールなら、そのままでかまいません)") },
            place_ok: here, v1: t.contract == Contract::V1, mode: (if t.launch_mode.is_empty() { "desktop".to_string() } else { t.launch_mode.clone() }).into(),
            port: if t.port > 0 { t.port.to_string().into() } else { ss("") }, start_args: t.start_args.clone().into(),
            stop_method: STOP_METHODS.iter().position(|m| *m == t.stop_method).unwrap_or(0) as i32,
            ui_mode: UI_MODES.iter().position(|m| *m == t.ui_mode).unwrap_or(0) as i32,
            note: args_note.into(), hint: hint.into(), pcs: pcs_text.into(),
            blocked: blocked.is_some(), blocked_text: blocked.unwrap_or_default().into(),
        });
    }
    // 印
    let launcher_mark = marks.get(fleet::LAUNCHER_MARK);
    w.set_launcher_marked(launcher_mark.is_some());
    w.set_launcher_mark_text(launcher_mark.map(|m| format!("ランチャーを更新中 ({} から・{})", m.started_at.get(..16).unwrap_or(&m.started_at), m.started_by)).unwrap_or_default().into());
    w.set_marks(model(marks.iter().filter(|(k, _)| k.as_str() != fleet::LAUNCHER_MARK).map(|(k, m)| Mark {
        name: (if m.name.is_empty() { k.clone() } else { m.name.clone() }).into(),
        text: format!("({} から・{})", m.started_at.get(..16).unwrap_or(&m.started_at), m.started_by).into(), app_id: k.clone().into(),
    }).collect()));
    // 表
    let colors = [(0x3d, 0x7b, 0xd9), (0xc9, 0x7a, 0x1e), (0x2f, 0x9e, 0x5e), (0xc8, 0x4b, 0x4b), (0x8b, 0x5c, 0xc9), (0x1f, 0x9a, 0xa8)];
    let cols: Vec<&Entry> = c.entries.iter().filter(|e| !e.delete).collect();
    w.set_matrix_tools(model(cols.iter().enumerate().map(|(i, e)| {
        let (r, g, b) = colors[i % colors.len()];
        let name = if e.tool.display_name.is_empty() { e.tool.app_id.clone() } else { e.tool.display_name.clone() };
        MatrixTool { letter: name.chars().next().map(|ch| ch.to_string()).unwrap_or_default().into(), color: Color::from_rgb_u8(r, g, b), name: name.into(), present: present(e) }
    }).collect()));
    let (login, pcname) = fleet::this_pc();
    let me = c.master.as_ref().and_then(|m| m.row_for(&login, &pcname)).map(|r| r.pc_no);
    w.set_rows(model(c.pcs.iter().map(|(r, deleted)| PcRow {
        no: r.pc_no as i32, me: Some(r.pc_no) == me && r.pc_no != 0, login: r.login_id.clone().into(), pc: r.pc_name.clone().into(), note: r.note.clone().into(),
        checks: model(cols.iter().enumerate().map(|(ci, e)| if e.tool_no != 0 { r.tool_nos.contains(&e.tool_no) } else { r.tool_nos.contains(&-(ci as i64 + 1)) }).collect()),
        enabled: r.enabled, deleted: *deleted,
    }).collect()));
    w.set_legend(ss(&format!("★ この端末 ({login} / {pcname}) の行はいちばん上・列の下の「なし」= この端末に起動ファイルが無いツール (この端末では出ません)。× で消した行は、保存するまで［元に戻す］で戻せます")));
}

/// 画面の詳しい設定を、選んでいるツールへ写す
fn pull_detail(ctl: &Rc<RefCell<Ctl>>) {
    let mut c = ctl.borrow_mut();
    let d = c.w.get_detail();
    let i = c.selected;
    let Some(e) = c.entries.get_mut(i) else { return };
    e.tool.display_name = d.name.to_string();
    e.tool.enabled = d.enabled;
    e.delete = d.delete;
    e.start_text = d.start_command.to_string();
    let resolved = launcher::master::MasterTool { start_command: e.start_text.clone(), ..Default::default() }.candidates().into_iter().find(|p| Path::new(p).is_file());
    e.tool.start_command = resolved.unwrap_or_else(|| e.start_text.split(';').next().unwrap_or("").trim().to_string());
    if d.v1 {
        e.tool.contract = Contract::V1;
        e.tool.launch_mode = d.mode.to_string();
        e.tool.port = 0;
    } else {
        e.tool.contract = Contract::Legacy;
        e.tool.launch_mode.clear();
        e.tool.port = d.port.trim().parse().unwrap_or(0);
        e.tool.start_args = d.start_args.to_string();
        e.tool.stop_method = STOP_METHODS.get(d.stop_method as usize).unwrap_or(&"auto").to_string();
        e.tool.ui_mode = UI_MODES.get(d.ui_mode as usize).unwrap_or(&"").to_string();
    }
}

/// 表の入力を写す (行の名前・チェック)
fn pull_rows(ctl: &Rc<RefCell<Ctl>>) {
    let mut c = ctl.borrow_mut();
    let rows = c.w.get_rows();
    let cols: Vec<(usize, i64)> = c.entries.iter().enumerate().filter(|(_, e)| !e.delete).map(|(i, e)| (i, e.tool_no)).collect();
    for (ri, row) in rows.iter().enumerate() {
        let Some((pc, _)) = c.pcs.get_mut(ri) else { continue };
        pc.login_id = row.login.to_string();
        pc.pc_name = row.pc.to_string();
        pc.note = row.note.to_string();
        pc.enabled = row.enabled;
        let mut nos = Vec::new();
        for (ci, on) in row.checks.iter().enumerate() {
            if !on { continue; }
            if let Some((ei, no)) = cols.get(ci) { nos.push(if *no != 0 { *no } else { -(*ei as i64 + 1) }); }
        }
        // 画面が知らないツール (ほかの PC が足したもの) の結びつきは残す
        let known: Vec<i64> = cols.iter().map(|(_, n)| *n).collect();
        let keep: Vec<i64> = pc.tool_nos.iter().filter(|n| **n > 0 && !known.contains(n)).cloned().collect();
        nos.extend(keep);
        pc.tool_nos = nos;
    }
}

fn wire(ctl: &Rc<RefCell<Ctl>>) {
    let w = ctl.borrow().w.clone_strong();
    macro_rules! on { ($name:ident, $f:expr) => {{ let ctl = ctl.clone(); w.$name(move || $f(&ctl)); }}; }
    w.on_select({ let ctl = ctl.clone(); move |i| { pull_detail(&ctl); ctl.borrow_mut().selected = i as usize; render(&ctl); } });
    on!(on_detail_changed, |ctl: &Rc<RefCell<Ctl>>| { pull_detail(ctl); let c = ctl.borrow(); let d = c.w.get_detail(); let mut items: Vec<ToolItem> = c.w.get_tools().iter().collect(); if let Some(it) = items.get_mut(c.selected) { it.name = d.name.clone(); it.deleted = d.delete; } c.w.set_tools(model(items)); });
    on!(on_contract_changed, |ctl: &Rc<RefCell<Ctl>>| { pull_detail(ctl); render(ctl); });
    on!(on_recommend, |ctl: &Rc<RefCell<Ctl>>| {
        pull_detail(ctl);
        let mut c = ctl.borrow_mut();
        let i = c.selected;
        if let Some(e) = c.entries.get_mut(i) {
            let (args, why) = probe::recommend_start_args(&e.tool.start_command);
            e.tool.start_args = args;
            drop(c);
            render(ctl);
            let c = ctl.borrow();
            let mut d = c.w.get_detail();
            d.note = why.into();
            c.w.set_detail(d);
        }
    });
    on!(on_browse, |ctl: &Rc<RefCell<Ctl>>| {
        pull_detail(ctl);
        let start = { let c = ctl.borrow(); c.entries.get(c.selected).map(|e| Path::new(&e.tool.start_command).parent().map(|p| p.display().to_string()).unwrap_or_default()).unwrap_or_default() };
        let chosen = native::pick_entry_file(Some(ctl.borrow().w.window()), &start);
        if let Some(path) = chosen {
            let mut c = ctl.borrow_mut();
            let i = c.selected;
            if let Some(e) = c.entries.get_mut(i) {
                let text = path.display().to_string();
                e.tool.start_command = text.clone();
                e.start_text = master_write::portable(&text);
                let f = probe::probe_tool_folder(&text);
                if e.tool.port == 0 && f.port > 0 && e.tool.contract == Contract::Legacy { e.tool.port = f.port; }
            }
            drop(c);
            render(ctl);
        }
    });
    on!(on_add_tool, |ctl: &Rc<RefCell<Ctl>>| add_tool(ctl));
    w.on_move_tool({ let ctl = ctl.clone(); move |d| {
        pull_detail(&ctl);
        let mut c = ctl.borrow_mut();
        let i = c.selected as i32;
        let j = i + d;
        if j < 0 || j as usize >= c.entries.len() { return; }
        c.entries.swap(i as usize, j as usize);
        c.selected = j as usize;
        drop(c);
        render(&ctl);
    } });
    w.on_tool_name_clicked({ let ctl = ctl.clone(); move |ci| {
        pull_rows(&ctl);
        let idx = { let c = ctl.borrow(); c.entries.iter().enumerate().filter(|(_, e)| !e.delete).nth(ci as usize).map(|(i, _)| i) };
        if let Some(i) = idx { ctl.borrow_mut().selected = i; let w = ctl.borrow().w.clone_strong(); w.set_section("tools".into()); render(&ctl); }
    } });
    on!(on_cell_changed, |ctl: &Rc<RefCell<Ctl>>| pull_rows(ctl));
    on!(on_add_pc, |ctl: &Rc<RefCell<Ctl>>| { pull_rows(ctl); ctl.borrow_mut().pcs.push((MasterPc { enabled: true, ..Default::default() }, false)); render(ctl); });
    on!(on_add_this_pc, |ctl: &Rc<RefCell<Ctl>>| {
        pull_rows(ctl);
        let (login, pc) = fleet::this_pc();
        let exists = ctl.borrow().pcs.iter().any(|(r, d)| !d && r.login_id.eq_ignore_ascii_case(&login) && r.pc_name.eq_ignore_ascii_case(&pc));
        if exists { let app = ctl.borrow().app.clone(); message(&app, "PCごとの表示", "この端末の行はもうあります。", &["OK"], -1, |_| {}); return; }
        ctl.borrow_mut().pcs.insert(0, (MasterPc { login_id: login, pc_name: pc, enabled: true, ..Default::default() }, false));
        render(ctl);
    });
    w.on_remove_pc({ let ctl = ctl.clone(); move |i| { pull_rows(&ctl); if let Some(r) = ctl.borrow_mut().pcs.get_mut(i as usize) { r.1 = true; } render(&ctl); } });
    w.on_restore_pc({ let ctl = ctl.clone(); move |i| { if let Some(r) = ctl.borrow_mut().pcs.get_mut(i as usize) { r.1 = false; } render(&ctl); } });
    on!(on_browse_master, |ctl: &Rc<RefCell<Ctl>>| {
        let chosen = native::pick_master_file(Some(ctl.borrow().w.window()), "");
        if let Some(p) = chosen { ctl.borrow().w.set_master_path(p.display().to_string().into()); ctl.borrow().w.set_master_changed(true); }
    });
    on!(on_reload_master, |ctl: &Rc<RefCell<Ctl>>| load(ctl));
    on!(on_use_master, |ctl: &Rc<RefCell<Ctl>>| { let c = ctl.borrow(); let changed = c.w.get_master_path().to_string() != c.master_before; c.w.set_master_changed(changed); });
    on!(on_browse_log, |ctl: &Rc<RefCell<Ctl>>| { if let Some(p) = native::pick_folder(Some(ctl.borrow().w.window()), "ログの出力先を選ぶ") { ctl.borrow().w.set_log_dir(p.display().to_string().into()); } });
    on!(on_open_log, |ctl: &Rc<RefCell<Ctl>>| { let dir = ctl.borrow().app.borrow().trace.dir.clone(); let _ = std::fs::create_dir_all(&dir); native::open_folder(&dir); });
    on!(on_open_dist, |ctl: &Rc<RefCell<Ctl>>| { let dir = ctl.borrow().app.borrow().p.distribution_dir(); native::open_folder(&dir); });
    on!(on_make_dist, |ctl: &Rc<RefCell<Ctl>>| make_dist(ctl));
    on!(on_replace_from_dist, |ctl: &Rc<RefCell<Ctl>>| replace_from_dist(ctl));
    on!(on_change_password, |ctl: &Rc<RefCell<Ctl>>| change_password(ctl));
    on!(on_begin_tool_update, |ctl: &Rc<RefCell<Ctl>>| begin_update(ctl, false));
    on!(on_show_tool_update, |ctl: &Rc<RefCell<Ctl>>| { let id = { let c = ctl.borrow(); c.entries.get(c.selected).map(|e| e.tool.app_id.clone()).unwrap_or_default() }; show_update(ctl, &id, false); });
    on!(on_begin_launcher_update, |ctl: &Rc<RefCell<Ctl>>| begin_update(ctl, true));
    on!(on_show_launcher_update, |ctl: &Rc<RefCell<Ctl>>| show_update(ctl, fleet::LAUNCHER_MARK, true));
    w.on_end_mark({ let ctl = ctl.clone(); move |id| end_update(&ctl, id.as_str()) });
    on!(on_save_clicked, |ctl: &Rc<RefCell<Ctl>>| save(ctl));
    on!(on_cancel_clicked, |ctl: &Rc<RefCell<Ctl>>| cancel(ctl));
}

fn add_tool(ctl: &Rc<RefCell<Ctl>>) {
    pull_detail(ctl);
    let chosen = native::pick_entry_file(Some(ctl.borrow().w.window()), "");
    let Some(path) = chosen else { return };
    let text = path.display().to_string();
    let f = probe::probe_tool_folder(&text);
    let is_exe = text.to_lowercase().ends_with(".exe");
    let app_id = if f.app_id.is_empty() { if is_exe { probe::exe_app_id(&path) } else { probe::script_app_id(&path) } } else { f.app_id.clone() };
    if ctl.borrow().entries.iter().any(|e| e.tool.app_id == app_id && !e.delete) {
        let app = ctl.borrow().app.clone();
        message(&app, "ツールを追加", &format!("同じアプリID ({app_id}) のツールがもうあります。"), &["OK"], -1, |_| {});
        return;
    }
    let name = if f.display_name.is_empty() { path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { f.display_name.clone() };
    let mut t = Tool::new(&app_id, &name);
    t.start_command = text.clone();
    t.port = f.port;
    t.ui_mode = f.ui_mode.clone();
    t.start_args = probe::recommend_start_args(&text).0;
    t.stop_method = "auto".into();
    t.enabled = true;
    // 新しく足すツールも、既定は旧方式 (新方式は利用者が選ぶ)
    let mut c = ctl.borrow_mut();
    c.entries.push(Entry { tool: t, tool_no: 0, master: None, delete: false, start_text: master_write::portable(&text) });
    c.selected = c.entries.len() - 1;
    drop(c);
    ctl.borrow().w.set_section("tools".into());
    render(ctl);
}

fn save(ctl: &Rc<RefCell<Ctl>>) {
    pull_detail(ctl);
    pull_rows(ctl);
    let c = ctl.borrow();
    let app = c.app.clone();
    // 入力を確かめる
    for e in c.entries.iter().filter(|e| !e.delete) {
        if e.tool.contract == Contract::Legacy && e.tool.port < 0 {
            message(&app, "保存", &format!("{} のポートが正しくありません。", e.tool.display_name), &["OK"], -1, |_| {});
            return;
        }
        if e.start_text.trim().is_empty() {
            message(&app, "保存", &format!("{} の起動ファイルを入れてください。", e.tool.display_name), &["OK"], -1, |_| {});
            return;
        }
    }
    let a = app.borrow();
    let Some(s) = a.settings() else { return };
    let p = a.p.clone();
    let home = p.home.clone();
    drop(a);
    let _ = s.backup(&p);
    let w = c.w.clone_strong();
    // 1. マスタ (使うとき)
    let mut problem = String::new();
    let new_master_text = w.get_master_path().to_string();
    if let Some(m) = &c.master {
        let tools: Vec<MasterTool> = c.entries.iter().filter(|e| !e.delete).map(|e| {
            let base = e.master.clone().unwrap_or_default();
            MasterTool {
                tool_no: e.tool_no, name: e.tool.display_name.clone(), start_command: e.start_text.clone(), order_no: 0, note: base.note,
                app_id: e.tool.app_id.clone(),
                start_args: if e.tool.contract == Contract::V1 { None } else { Some(e.tool.start_args.clone()) },
                port: if e.tool.contract == Contract::V1 { None } else { Some(e.tool.port) },
                stop_method: e.tool.stop_method.clone(), ui_mode: Some(e.tool.ui_mode.clone()),
                contract: e.tool.contract.as_str().to_string(), launch_mode: e.tool.launch_mode.clone(),
                v1: base.v1, // 広げた版の列は、ここでは書かない (write_catalog は触らない)
            }
        }).collect();
        let deleted_tools: Vec<i64> = c.entries.iter().filter(|e| e.delete && e.tool_no != 0).map(|e| e.tool_no).collect();
        // 新しいツールの参照 -(全体の番号+1) を、消すツールを除いた並びの番号に直す
        let alive: Vec<usize> = c.entries.iter().enumerate().filter(|(_, e)| !e.delete).map(|(i, _)| i).collect();
        let pcs: Vec<MasterPc> = c.pcs.iter().filter(|(_, d)| !d).map(|(r, _)| {
            let mut r = r.clone();
            r.tool_nos = r.tool_nos.iter().filter_map(|n| if *n < 0 { alive.iter().position(|i| *i as i64 == -n - 1).map(|k| -(k as i64) - 1) } else { Some(*n) }).collect();
            r
        }).collect();
        let deleted_pcs: Vec<i64> = c.pcs.iter().filter(|(r, d)| *d && r.pc_no != 0).map(|(r, _)| r.pc_no).collect();
        if let Err(e) = master_write::write_catalog(&m.path, &tools, &deleted_tools, &pcs, &deleted_pcs, &c.known_tools) {
            message(&app, "保存", &format!("ツール管理マスタに書けませんでした。\n{e}\n\n何も書いていません。"), &["OK"], -1, |_| {});
            return;
        }
    }
    // 2. この端末の設定DB
    for e in &c.entries {
        if e.delete {
            let _ = s.delete(&e.tool.app_id);
            continue;
        }
        if e.master.is_none() || e.tool_no == 0 || Path::new(&e.tool.start_command).is_file() {
            if let Err(err) = s.save(&e.tool) { problem = err.to_string(); }
        }
    }
    let set = |k: &str, v: &str| { let _ = s.set_pc_setting(k, v); };
    set("pc_mode", &w.get_pc_mode());
    set("bar_position_idle", POSITION_KEYS[(w.get_idle_position().max(0) as usize).min(6)]);
    set("bar_position_active", POSITION_KEYS[(w.get_active_position().max(0) as usize).min(6)]);
    set("bar_select_over", &w.get_select_over().max(0).to_string());
    set("log_dir", &w.get_log_dir());
    if new_master_text != c.master_before {
        set(sync::MASTER_KEY, &new_master_text);
    }
    // 3. 反映 (マスタの行のとおりにそろえる)
    let r = sync::sync(&s, &home, &new_master_text);
    app.borrow_mut().last_sync = r;
    app.borrow().trace.event(&Event { kind: "設定を保存".into(), result: if problem.is_empty() { trace::OK.into() } else { trace::WARNING.into() }, cause: problem.clone(), ..Default::default() });
    drop(c);
    close(ctl);
    app::reload_tools(&app);
    if !problem.is_empty() {
        message(&app, "保存", &format!("保存しましたが、一部を書けませんでした: {problem}"), &["OK"], -1, |_| {});
    }
}

fn cancel(ctl: &Rc<RefCell<Ctl>>) {
    close(ctl);
}

fn close(ctl: &Rc<RefCell<Ctl>>) {
    let app = ctl.borrow().app.clone();
    let _ = ctl.borrow().w.hide();
    CURRENT.with(|c| *c.borrow_mut() = None);
    app.borrow_mut().settings_open = false;
    app::place_bar(&app, true);
    // 閉じるのを待っていたランチャーの更新があれば、ここで閉じる
    if app.borrow().launcher_mark && !app.borrow().trial {
        app.borrow_mut().launcher_mark = false;
    }
}

fn make_dist(ctl: &Rc<RefCell<Ctl>>) {
    let app = ctl.borrow().app.clone();
    let target = app.borrow().p.distribution_settings();
    let ctl2 = ctl.clone();
    message(&app, "配布先フォルダ", &format!("この端末の設定から、配布先フォルダを作ります (作り直します)。\n作る場所: {}\n\n管理者パスワードには触りません。", target.parent().unwrap_or(Path::new("")).display()), &["キャンセル", "作る"], -1, move |i| {
        if i != 1 { return; }
        let app = ctl2.borrow().app.clone();
        let a = app.borrow();
        let s = a.settings();
        let tools = s.as_ref().and_then(|s| swaps::base_tools(s).ok()).unwrap_or_default();
        let w = ctl2.borrow().w.clone_strong();
        let r = distribution::export_tools(&target, &tools, &a.p.home, app::VERSION,
            POSITION_KEYS[(w.get_idle_position().max(0) as usize).min(6)], POSITION_KEYS[(w.get_active_position().max(0) as usize).min(6)],
            &w.get_log_dir(), &w.get_master_path());
        drop(a);
        let text = match r { Ok(()) => format!("配布先フォルダを作りました。\n{}\n\nランチャーのフォルダーごと配ってください。", target.display()), Err(e) => format!("作れませんでした: {e}") };
        message(&app, "配布先フォルダ", &text, &["OK"], -1, |_| {});
        w.set_dist_state(distribution::state_text(&target).into());
    });
}

fn replace_from_dist(ctl: &Rc<RefCell<Ctl>>) {
    let app = ctl.borrow().app.clone();
    let path = app.borrow().p.distribution_settings();
    let dist = distribution::load_settings(&path).unwrap_or_default();
    let names: Vec<String> = dist.tools.iter().map(|t| t.display_name.clone().filter(|n| !n.is_empty()).unwrap_or(t.app_id.clone())).collect();
    let ctl2 = ctl.clone();
    message(&app, "配布先フォルダ", &format!("この端末の設定を、配布先フォルダの内容で置き換えます。\n\n  {}\n\nこの端末で直した値は上書きされます。この画面で直してまだ保存していない内容も使いません。\n(配布先フォルダに無いツールと、この端末に無い起動ファイルはそのままにします)\n\nよろしいですか?", names.join("、")), &["キャンセル", "置き換える"], 1, move |i| {
        if i != 1 { return; }
        let app = ctl2.borrow().app.clone();
        let (s, p) = { let a = app.borrow(); (a.settings(), a.p.clone()) };
        let Some(s) = s else { return };
        let _ = s.backup(&p);
        let _ = swaps::restore_bases(&s);
        let done = s.reload_from_distribution(&dist.tools, &p.home).unwrap_or_default();
        let _ = swaps::reapply(&s);
        app.borrow().trace.event(&Event { kind: "配布先フォルダで置き換え".into(), result: trace::OK.into(), detail: done.join("、"), ..Default::default() });
        close(&ctl2);
        app::reload_tools(&app);
        message(&app, "配布先フォルダ", &format!("{}件のツールを、配布先フォルダの内容で置き換えました。", done.len()), &["OK"], -1, |_| {});
    });
}

fn change_password(ctl: &Rc<RefCell<Ctl>>) {
    let app = ctl.borrow().app.clone();
    let path = app.borrow().p.password_file();
    let Ok(w) = ChangePasswordWindow::new() else { return };
    let ask_current = !matches!(distribution::password_state(&path), PasswordState::Default);
    w.set_ask_current(ask_current);
    let weak = w.as_weak();
    let ctl2 = ctl.clone();
    w.on_ok(move || {
        let Some(w) = weak.upgrade() else { return };
        if ask_current && !distribution::verify_password(&path, &w.get_current()) { w.set_problem("いまのパスワードが違います".into()); return; }
        if w.get_new1() != w.get_new2() { w.set_problem("新しいパスワードが2回で違います".into()); return; }
        if let Err(e) = distribution::validate_new_password(&w.get_new1()) { w.set_problem(e.to_string().into()); return; }
        match distribution::set_password(&path, &w.get_new1()) {
            Ok(()) => {
                let _ = w.hide();
                let c = ctl2.borrow();
                c.w.set_password_state("変えてあります".into());
                c.w.set_password_default(false);
                c.app.borrow().trace.event(&Event { kind: "管理者パスワードを変えた".into(), result: trace::OK.into(), ..Default::default() });
            }
            Err(e) => w.set_problem(format!("書けませんでした: {e}").into()),
        }
    });
    let weak2 = w.as_weak();
    w.on_cancel(move || { if let Some(w) = weak2.upgrade() { let _ = w.hide(); } });
    let _ = w.show();
    native::set_owner(w.window(), ctl.borrow().w.window());
    app::keep(w);
}

fn begin_update(ctl: &Rc<RefCell<Ctl>>, launcher_update: bool) {
    let c = ctl.borrow();
    let Some(m) = c.master.clone() else { return };
    let app = c.app.clone();
    let (app_id, name, start) = if launcher_update { (fleet::LAUNCHER_MARK.to_string(), "ランチャー".to_string(), String::new()) }
        else { let Some(e) = c.entries.get(c.selected) else { return }; (e.tool.app_id.clone(), e.tool.display_name.clone(), e.start_text.clone()) };
    drop(c);
    let text = if launcher_update { "全 PC のランチャーを閉じます (ツールは止めません)。\n上書きが終わったら［更新を終える］を押してください。各 PC のランチャーが自動で起動し直します。\n\nよろしいですか?".to_string() }
        else { format!("{name} を、全 PC で止めます。\n各 PC のランチャーがこのツールを止め、返事を書きます。処理中の PC は、利用者に知らせて待ちます。\n上書きが終わったら［更新を終える］を押してください。\n\nよろしいですか?") };
    let ctl2 = ctl.clone();
    message(&app, if launcher_update { "ランチャーの更新" } else { "ツールの更新" }, &text, &["キャンセル", "止める"], -1, move |i| {
        if i != 1 { return; }
        let app = ctl2.borrow().app.clone();
        match fleet::begin(&m.path, &app_id, &name, "", &start) {
            Ok(()) => { app.borrow().trace.event(&Event { kind: "更新のため全 PC で止める".into(), result: trace::INFO.into(), detail: name.clone(), ..Default::default() }); render(&ctl2); show_update(&ctl2, &app_id, launcher_update); }
            Err(e) => message(&app, "更新", &format!("印を付けられませんでした: {e}"), &["OK"], -1, |_| {}),
        }
    });
}

fn end_update(ctl: &Rc<RefCell<Ctl>>, app_id: &str) {
    let c = ctl.borrow();
    let Some(m) = c.master.clone() else { return };
    let start = c.entries.iter().find(|e| e.tool.app_id == app_id).map(|e| e.start_text.clone()).unwrap_or_default();
    let app = c.app.clone();
    drop(c);
    match fleet::end(&m.path, app_id, &start) {
        Ok(n) => { app.borrow().trace.event(&Event { kind: "更新を終える".into(), result: trace::INFO.into(), detail: format!("{app_id} ({n})"), ..Default::default() }); }
        Err(e) => message(&app, "更新", &format!("印を外せませんでした: {e}"), &["OK"], -1, |_| {}),
    }
    render(ctl);
}

fn show_update(ctl: &Rc<RefCell<Ctl>>, app_id: &str, launcher_update: bool) {
    let Some(m) = ctl.borrow().master.clone() else { return };
    let Ok(w) = UpdateStatusWindow::new() else { return };
    let name = if launcher_update { "ランチャー".to_string() } else { ctl.borrow().entries.iter().find(|e| e.tool.app_id == app_id).map(|e| e.tool.display_name.clone()).unwrap_or(app_id.to_string()) };
    w.set_heading(format!("「{name}」の更新").into());
    w.set_launcher(launcher_update);
    let fill = { let path = m.path.clone(); let id = app_id.to_string(); move |w: &UpdateStatusWindow| {
        let marks = fleet::under_maintenance(&path).unwrap_or_default();
        match marks.get(&id) {
            None => w.set_state_text("更新中ではありません (印は外れています)".into()),
            Some(mk) => w.set_state_text(format!("全 PC に{}よう頼んでいます ({} から・{})", if launcher_update { "閉じる" } else { "止める" }, mk.started_at.get(..16).unwrap_or(&mk.started_at), mk.started_by).into()),
        }
        let reports = fleet::reports(&path, &id).unwrap_or_default();
        let label = |s: &str| match s { "closed" => "閉じた", "stopped" => "止めた", "not_running" => "使っていない", "busy" => "処理中 (待っています)", "failed" => "止められない", "waiting" => "閉じるのを待っている", o => o }.to_string();
        let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
        for r in &reports { *counts.entry(label(&r.state)).or_default() += 1; }
        w.set_summary(counts.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join("  ・  ").into());
        let waiting = reports.iter().filter(|r| r.state == fleet::BUSY || r.state == fleet::FAILED || r.state == fleet::WAITING).count();
        w.set_verdict(if reports.is_empty() { "まだ返事がありません。各 PC のランチャーは 30 秒ごとに見ます".into() } else if waiting == 0 { "返事のあった PC はすべて止まりました。上書きしてから［更新を終える］を押してください".into() } else { format!("{waiting} 台が待っています").into() });
        w.set_rows(model(reports.iter().map(|r| ReportRow {
            who: format!("{} / {}", r.login_id, r.pc_name).into(), state: label(&r.state).into(), message: r.message.clone().into(), when: r.updated_at.clone().into(),
            can_force: r.state == fleet::BUSY || r.state == fleet::FAILED || r.state == fleet::WAITING, login: r.login_id.clone().into(), pc: r.pc_name.clone().into(),
        }).collect()));
    } };
    fill(&w);
    let fill = Rc::new(fill);
    { let weak = w.as_weak(); let f = fill.clone(); w.on_refresh(move || { if let Some(w) = weak.upgrade() { f(&w); } }); }
    { let path = m.path.clone(); let id = app_id.to_string(); let weak = w.as_weak(); let f = fill.clone();
      w.on_force(move |login, pc| { let _ = fleet::request_force(&path, &id, &login, &pc); if let Some(w) = weak.upgrade() { f(&w); } }); }
    { let ctl2 = ctl.clone(); let id = app_id.to_string(); let weak = w.as_weak();
      w.on_end_update(move || { end_update(&ctl2, &id); if let Some(w) = weak.upgrade() { let _ = w.hide(); } }); }
    { let weak = w.as_weak(); w.on_close_clicked(move || { if let Some(w) = weak.upgrade() { let _ = w.hide(); } }); }
    let _ = w.show();
    native::set_owner(w.window(), ctl.borrow().w.window());
    app::keep(w);
}

#[allow(dead_code)]
fn unused(_: PathBuf) {}
