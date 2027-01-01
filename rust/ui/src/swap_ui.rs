//! `ツールを入れ替える.bat`・`ツールを元に戻す.bat`・`ツールを全部のPCに広げる.bat`・`ツールを全部のPCで元に戻す.bat` の中身。
//! 聞く・選ぶ・ランチャーを閉じて起動し直す所だけをここに置き、仕事は `launcher::toolswap` が行う。
//!
//! 入れ替えの順 (途中で失敗したら、何も変わっていない状態に戻す):
//!   zip を確かめる → どのツールか → 新しいフォルダーに置く → 聞く → ランチャーを閉じる → ツールを閉じる →
//!   手元の写し → 設定を引き継ぐ → 新しい版を試しに起動して止める → この PC だけ切り替える → ランチャーを起動し直す

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use launcher::placement::Placement;
use launcher::settings::{Settings, Tool};
use launcher::swaps::{self, Spread, Swaps};
use launcher::toolswap::{self, Item};
use launcher::trace::{self, Event, Trace};
use launcher::{deploy, distribution, guard, master, sync, webview2};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::app::{ask_blocking, close_launcher_now, start_vbs, test_fail, wait_for_launcher, Options, QUIET, VERSION};
use crate::{native, ChoiceRow, ChooserWindow};

pub const ACTIONS: [&str; 4] = ["--switch-tool", "--tool-back", "--spread-tool", "--unspread-tool"];
/// この版より前のランチャーは、この PC だけの版を知らない (次の起動でマスタの内容に戻してしまう)
const NEEDS: &str = "2.0.0-alpha.2";
const SAME: &str = "何も変えていません。";

struct Ctx {
    p: Placement,
    s: Settings,
    t: Trace,
}

pub fn run(opts: &Options, action: &str, files: &[PathBuf], choose: Option<&str>) -> Result<String, String> {
    let home = opts.home.clone().map(|h| launcher::normalize_lexically(&h)).ok_or("ランチャーのフォルダーが分かりません (bat から起動してください)")?;
    let local = opts.local.clone().unwrap_or_else(launcher::placement::default_local_root);
    let p = Placement::new(home, local);
    let c = open(p)?;
    let r = match action {
        "--switch-tool" => switch_tool(&c, files),
        "--tool-back" => tool_back(&c, choose),
        "--spread-tool" => spread(&c, choose),
        _ => unspread(&c, choose),
    };
    let kind = match action { "--switch-tool" => "ツールの入れ替え", "--tool-back" => "ツールを元に戻す", "--spread-tool" => "ツールを全部の PC に広げる", _ => "ツールを全部の PC で元に戻す" };
    let (result, text) = match &r { Ok(m) => (trace::OK, m), Err(m) => (trace::FAILED, m) };
    c.t.event(&Event { kind: kind.into(), result: result.into(), detail: text.replace('\n', " / "), ..Default::default() });
    r
}

/// この PC が、入れ替えを知っている新しいランチャーで動いているかを確かめて、設定を開く
fn open(p: Placement) -> Result<Ctx, String> {
    let how = "先に、同じフォルダーの「この PC を新しいランチャーにする.bat」をダブルクリックしてください。";
    match deploy::read_current(&p) {
        deploy::Current::Version(v) if deploy::compare_versions(&v, NEEDS).is_ge() => {}
        deploy::Current::Version(v) => return Err(format!("この PC の新しいランチャーが、古い版 ({v}) です。\n{how}\n{SAME}")),
        _ => return Err(format!("この PC は、まだ新しいランチャーになっていません。\n{how}\n{SAME}")),
    }
    if !p.settings_db().is_file() {
        return Err(format!("この PC のランチャーの設定がありません。ランチャーを一度起動してから、もう一度行ってください。\n{SAME}"));
    }
    let _ = p.ensure_local_dirs();
    let s = Settings::open(&p.settings_db()).map_err(|e| format!("設定DB を開けません: {e}\n{SAME}"))?;
    let dist = distribution::load_settings(&p.distribution_settings()).unwrap_or_default();
    let own = s.get_pc_setting("log_dir").unwrap_or_default();
    let t = Trace::new(&p.logs_dir(), if own.trim().is_empty() { &dist.log_dir } else { &own }, VERSION);
    Ok(Ctx { p, s, t })
}

fn master_path(c: &Ctx) -> Option<PathBuf> {
    let own = c.s.get_pc_setting(sync::MASTER_KEY).unwrap_or_default();
    let text = if own.trim().is_empty() { distribution::load_settings(&c.p.distribution_settings()).unwrap_or_default().tool_master } else { own };
    (!text.trim().is_empty()).then(|| master::path_for(&text, &c.p.home))
}

fn with_same(e: String) -> String {
    format!("{e}\n\n{SAME}")
}

/// ランチャーを閉じて、仕事をして、起動し直す (失敗しても起動し直す)
fn with_launcher_closed<T>(c: &Ctx, work: impl FnOnce() -> Result<T, String>) -> Result<(T, String), String> {
    let lock = c.p.lock_file();
    let was = guard::real_launcher_running(&lock);
    if let Some(info) = &was {
        close_launcher_now(info).map_err(with_same)?;
    }
    let r = work();
    let mut note = String::new();
    // 失敗したときは、動いていたときだけ起動し直す (元の状態にする)
    if r.is_ok() || was.is_some() {
        start_vbs(&c.p.shared_app_dir().join("Start.vbs"));
        if !wait_for_launcher(&lock, 60) {
            note = "\n(ランチャーの起動を確かめられませんでした。いつものアイコンから起動してください)".into();
        }
    }
    match r {
        Ok(v) => Ok((v, note)),
        Err(e) => Err(format!("{e}{note}")),
    }
}

// ------------------------------------------------------------------ 入れ替える
fn old_version(c: &Ctx, app_id: &str) -> String {
    Swaps::load(&c.s).0.get(app_id).and_then(|w| w.top().map(|p| format!("版 {}", p.version))).unwrap_or_else(|| "いまの版".into())
}

fn switch_tool(c: &Ctx, files: &[PathBuf]) -> Result<String, String> {
    let zip = match files {
        [] if QUIET.load(std::sync::atomic::Ordering::Relaxed) => return Err(format!("zip が指定されていません。\n{SAME}")),
        [] => native::pick_zip(None, "").ok_or(format!("zip が選ばれなかったので、やめました。\n{SAME}"))?,
        [one] => one.clone(),
        _ => return Err(format!("zip は1つだけ重ねてください (1度に入れ替えるのは1つのツールです)。\n{SAME}")),
    };
    let found = toolswap::inspect(&c.p, &zip).map_err(with_same)?;
    let base = toolswap::match_registered(&c.s, &found).map_err(with_same)?;
    let webview = webview2::installed();
    let mode = swaps::mode_for(&found.app_id, &base, webview).ok_or_else(|| with_same(format!(
        "「{}」は窓だけのツールですが、この PC には、窓に要る部品 (WebView2) が入っていません。\nこの PC では、前の版のまま使ってください (WebView2 を入れれば、入れ替えられます)。", base.display_name)))?;
    let placed = toolswap::place(&c.p, &found).map_err(with_same)?;
    let id = found.app_id.clone();
    drop(found); // 展開した所を片付ける
    let r = switch_placed(c, &base, &id, &placed, mode, webview);
    if r.is_err() { placed.undo(); }
    r
}

fn switch_placed(c: &Ctx, base: &Tool, id: &str, placed: &toolswap::Placed, mode: launcher::contract::Mode, webview: bool) -> Result<String, String> {
    test_fail("tool_place").map_err(with_same)?;
    let app_id = base.app_id.clone();
    let now = c.s.get(&app_id).ok().flatten().ok_or_else(|| with_same("登録を読めませんでした。".into()))?;
    let had = Swaps::load(&c.s).0.get(&app_id).and_then(|w| w.top().cloned());
    if had.as_ref().map(|t| t.version == placed.version).unwrap_or(false) {
        return Ok(format!("「{}」は、もうこの版 ({}) です。\n{SAME}", base.display_name, placed.version));
    }
    let running = toolswap::is_running(&c.p, &now);
    let old = old_version(c, &app_id);
    let text = format!("「{}」を、この PC だけ新しい版に入れ替えます。\n\n  {old} → 版 {} ({})\n\n{}ほかの PC は変わりません。手元の設定やデータは、先に写しを取ります。\n途中で、ランチャーが一度閉じ、新しい版の画面が確かめのために一度出て閉じます。\n\nよろしいですか?",
        base.display_name, placed.version, if mode == launcher::contract::Mode::Desktop { "窓" } else if webview { "ブラウザ" } else { "ブラウザ。この PC には窓に要る部品 WebView2 が無いため" },
        if running { "このツールは、いま動いています。［はい］を押すと閉じます (処理中なら、閉じずにやめます)。\n" } else { "" });
    if ask_blocking(&text, &["いいえ", "はい"]) != 1 {
        return Err(format!("やめました。\n{SAME}"));
    }
    let old_folder = PathBuf::from(now.start_command.trim().trim_matches('"')).parent().map(Path::to_path_buf).unwrap_or_default();
    let ((backup, carried, version), note) = with_launcher_closed(c, || {
        if running { toolswap::stop_current(&c.p, &c.t, &now).map_err(with_same)?; }
        let dirs = toolswap::data_dirs(id, &[&old_folder, &placed.dir]);
        let backup = test_fail("tool_backup").and_then(|_| toolswap::backup(&c.p, id, &dirs))
            .map_err(|e| with_same(format!("手元の設定やデータの写しを取れなかったので、入れ替えをやめました。\n理由: {e}")))?;
        let carried = toolswap::carry(&old_folder, placed, id, false).map_err(with_same)?;
        let pin = toolswap::pin_for(base, id, placed, mode);
        let version = test_fail("tool_start").and_then(|_| toolswap::try_start(&c.p, &toolswap::preview(base, &pin)))
            .map_err(|e| with_same(format!("新しい版を試しに起動しましたが、使えませんでした。入れ替えをやめました。\n理由: {e}")))?;
        test_fail("tool_commit").map_err(with_same)?;
        swaps::add_pin(&c.s, &app_id, pin).map_err(|e| {
            let _ = swaps::reapply(&c.s);
            with_same(format!("設定を書けませんでした: {e}"))
        })?;
        Ok((backup, carried, version))
    })?;
    let version = if version.is_empty() || version == placed.version { placed.version.clone() } else { format!("{} (画面の表示は {version})", placed.version) };
    Ok(format!("「{}」を、この PC だけ版 {version} に入れ替えました。\n画面: {}\n{}手元の写し: {}\n\nランチャーのバーから起動して、いつもの操作を確かめてください。\n戻すときは「ツールを元に戻す.bat」です。{note}",
        base.display_name, if mode == launcher::contract::Mode::Desktop { "窓" } else { "ブラウザ" },
        if carried.is_empty() { String::new() } else { format!("引き継いだ設定: {} 個\n", carried.len()) }, backup.display()))
}

// ------------------------------------------------------------------ 戻す
fn tool_back(c: &Ctx, choose: Option<&str>) -> Result<String, String> {
    let items = toolswap::revertible(&c.s);
    if items.is_empty() {
        return Err(format!("この PC には、入れ替えたツールがありません。\n{SAME}"));
    }
    let it = pick("ツールを元に戻す", "前の版に戻すツールを選んでください。\nこの PC だけ戻ります。新しい版で入れたデータは消えません。", "戻す", items, choose)?;
    let now = c.s.get(&it.app_id).ok().flatten().ok_or_else(|| with_same("登録を読めませんでした。".into()))?;
    let running = toolswap::is_running(&c.p, &now);
    if ask_blocking(&format!("「{}」を、この PC だけ前の版に戻します。\n{}\n\n{}ランチャーは一度閉じて、起動し直します。データは消えません。\n\nよろしいですか?", it.name, it.detail,
                             if running { "このツールは、いま動いています。［はい］を押すと閉じます (処理中なら、閉じずにやめます)。\n" } else { "" }), &["いいえ", "はい"]) != 1 {
        return Err(format!("やめました。\n{SAME}"));
    }
    let spread = master_path(c).and_then(|m| master::read(&m).ok()).and_then(|m| {
        let base = swaps::base_tools(&c.s).ok()?.into_iter().find(|t| t.app_id == it.app_id)?;
        m.tools.iter().find(|t| sync::local_match(t, [&base]).is_some()).and_then(|t| Spread::parse(&t.v1))
    });
    let ((gone, row, backup), note) = with_launcher_closed(c, || {
        if running { toolswap::stop_current(&c.p, &c.t, &now).map_err(with_same)?; }
        let id = if now.contract_app_id.is_empty() { &now.app_id } else { &now.contract_app_id };
        let folder = Path::new(&now.start_command).parent().map(Path::to_path_buf).unwrap_or_default();
        let backup = test_fail("tool_backup").and_then(|_| toolswap::backup(&c.p, id, &toolswap::data_dirs(id, &[&folder])))
            .map_err(|e| with_same(format!("手元の設定やデータの写しを取れなかったので、戻すのをやめました。\n理由: {e}")))?;
        let (gone, row) = swaps::pop_pin(&c.s, &it.app_id, spread.as_ref()).map_err(|e| with_same(format!("設定を書けませんでした: {e}")))?;
        Ok((gone, row, backup))
    })?;
    let missing = if Path::new(row.start_command.trim().trim_matches('"')).is_file() { "" } else { "\n(前の版の起動ファイルが見えません。共有フォルダーにつながっているか確かめてください)" };
    Ok(format!("「{}」を、この PC だけ前の版に戻しました (版 {} をやめました)。\nデータはそのままです。念のための写し: {}{missing}{note}", it.name, gone.version, backup.display()))
}

// ------------------------------------------------------------------ 全部の PC
fn need_master(c: &Ctx) -> Result<PathBuf, String> {
    let m = master_path(c).ok_or_else(|| with_same("ツール管理マスタを使っていないので、全部の PC には広げられません。\nそれぞれの PC で「ツールを入れ替える.bat」を行ってください。".into()))?;
    if m.is_file() { Ok(m) } else { Err(with_same(format!("ツール管理マスタにつながりません: {}", m.display()))) }
}

fn spread(c: &Ctx, choose: Option<&str>) -> Result<String, String> {
    let m = need_master(c)?;
    let items = toolswap::spreadable(&c.s);
    if items.is_empty() {
        return Err(format!("この PC で入れ替えて、まだ広げていないツールがありません。\n先に1台で「ツールを入れ替える.bat」を行い、使って確かめてください。\n{SAME}"));
    }
    let it = pick("ツールを全部のPCに広げる", "全部の PC に広げるツールを選んでください。\nこの PC で使って、問題の無かったものだけにしてください。", "広げる", items, choose)?;
    if ask_blocking(&format!("「{}」を、全部の PC に広げます。\n{}\n\n新しいランチャーの PC は、次に起動したときから、この版になります。\nいまのランチャーの PC は変わりません。\n\nこの PC で、起動・いつもの操作・印刷・停止を確かめましたか?\n［はい］を押すと、ツール管理マスタに書きます (先に写しを取ります)。", it.name, it.detail), &["いいえ", "はい"]) != 1 {
        return Err(format!("やめました。\n{SAME}"));
    }
    toolswap::spread(&c.p, &c.s, &m, &it.app_id).map_err(with_same)
}

fn unspread(c: &Ctx, choose: Option<&str>) -> Result<String, String> {
    let m = need_master(c)?;
    let items = master::read(&m).map(|m| toolswap::spread_now(&m)).map_err(|e| with_same(format!("ツール管理マスタを読めません: {e}")))?;
    if items.is_empty() {
        return Err(format!("全部の PC に広げたツールがありません。\n{SAME}"));
    }
    let it = match choose {
        Some(id) => Item { app_id: id.into(), name: id.into(), detail: String::new() },
        None => pick("ツールを全部のPCで元に戻す", "全部の PC で前の版に戻すツールを選んでください。\nデータは消えません。", "戻す", items, None)?,
    };
    if ask_blocking(&format!("「{}」を、全部の PC で前の版に戻します。\n{}\n\nそれぞれの PC で、次にランチャーを起動したときから戻ります。データは消えません。\n［はい］を押すと、ツール管理マスタに書きます (先に写しを取ります)。", it.name, it.detail), &["いいえ", "はい"]) != 1 {
        return Err(format!("やめました。\n{SAME}"));
    }
    toolswap::unspread(&c.p, &m, &it.app_id).map_err(with_same)
}

// ------------------------------------------------------------------ 一覧から選ぶ
fn pick(heading: &str, message: &str, ok: &str, items: Vec<Item>, choose: Option<&str>) -> Result<Item, String> {
    if let Some(id) = choose {
        return items.into_iter().find(|i| i.app_id == id).ok_or(format!("一覧にありません: {id}\n{SAME}"));
    }
    if QUIET.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(format!("選ぶツールが指定されていません。\n{SAME}"));
    }
    let w = ChooserWindow::new().map_err(|e| format!("選ぶ窓を出せません: {e}\n{SAME}"))?;
    w.set_heading(heading.into());
    w.set_message(message.into());
    w.set_ok_text(ok.into());
    w.set_rows(ModelRc::new(VecModel::from(items.iter().map(|i| ChoiceRow { name: i.name.as_str().into(), detail: i.detail.as_str().into() }).collect::<Vec<_>>())));
    let answer = Rc::new(Cell::new(-1));
    w.on_chosen({ let a = answer.clone(); let w = w.as_weak(); move |i| { a.set(i); if let Some(w) = w.upgrade() { let _ = w.hide(); } let _ = slint::quit_event_loop(); } });
    w.run().map_err(|e| format!("選ぶ窓を出せません: {e}\n{SAME}"))?;
    usize::try_from(answer.get()).ok().and_then(|i| items.into_iter().nth(i)).ok_or(format!("やめました。\n{SAME}"))
}
