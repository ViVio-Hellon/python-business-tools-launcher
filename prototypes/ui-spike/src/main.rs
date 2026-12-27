//! C0-1 画面の試作 (業務ツール統合ランチャー Rust 版)
//!
//! 確かめること:
//!   1. 枠なし・最前面・タスクバーに出さないバー (Slint の窓 + Win32 で拡張スタイルを直す)
//!   2. 日本語入力のある入力欄
//!   3. PC×ツール表に近い大きさの表 (30 行 × 18 列のチェック)
//!   4. 拡大率・作業領域 (タスクバーを除いた所)・複数画面に合わせた置き場所
//!   5. バージョン情報に AboutSlint (Slint Royalty-free License 2.0 の条件)
//!
//! 起動のしかた:
//!   ui-spike.exe                 ふつうに起動 (人が操作して確かめる)
//!   ui-spike.exe --software      ソフトウェア描画 (GPU を使わない) で起動
//!   ui-spike.exe --selftest OUT  自分で確かめて OUT (JSON) に書いて終わる (GitHub Actions 用)
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

slint::include_modules!();

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TOOL_COUNT: usize = 18;
const PC_COUNT: usize = 30;

#[derive(Default, Clone)]
struct Options {
    software: bool,
    selftest: Option<String>,
}

fn options() -> Options {
    let mut opts = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--software" => opts.software = true,
            "--selftest" => opts.selftest = args.next(),
            _ => {}
        }
    }
    opts
}

fn main() {
    let opts = options();
    if opts.software {
        // winit の窓に、GPU を使わないソフトウェア描画で描く
        std::env::set_var("SLINT_BACKEND", "winit-software");
    }
    let started = Instant::now();
    let bar = Bar::new().expect("バーを作れません");
    let workbench = Workbench::new().expect("入力と表の窓を作れません");
    let about = About::new().expect("バージョン情報の窓を作れません");
    about.set_version(SharedString::from(format!(
        "試作 {VERSION} / 描画: {}",
        if opts.software { "ソフトウェア" } else { "既定 (OpenGL)" }
    )));

    fill_table(&workbench);
    let monitor = Rc::new(RefCell::new(0usize));

    {
        let bar_weak = bar.as_weak();
        let monitor = monitor.clone();
        bar.on_move_center(move || place(&bar_weak, *monitor.borrow(), Anchor::Center));
    }
    {
        let bar_weak = bar.as_weak();
        let monitor = monitor.clone();
        bar.on_move_bottom_left(move || place(&bar_weak, *monitor.borrow(), Anchor::BottomLeft));
    }
    {
        let bar_weak = bar.as_weak();
        let monitor = monitor.clone();
        bar.on_next_monitor(move || {
            let count = win::monitor_count().max(1);
            let next = (*monitor.borrow() + 1) % count;
            *monitor.borrow_mut() = next;
            place(&bar_weak, next, Anchor::Center);
        });
    }
    {
        let wb = workbench.as_weak();
        bar.on_open_workbench(move || {
            if let Some(w) = wb.upgrade() {
                let _ = w.show();
            }
        });
    }
    {
        let ab = about.as_weak();
        bar.on_open_about(move || {
            if let Some(a) = ab.upgrade() {
                let _ = a.show();
            }
        });
    }
    bar.on_quit(|| {
        let _ = slint::quit_event_loop();
    });

    bar.show().expect("バーを出せません");

    // 窓ができてから Win32 のスタイルを直す (窓の手がかり HWND は表示のあとで取れる)
    let report: Rc<RefCell<serde_json::Map<String, serde_json::Value>>> = Rc::default();
    {
        let bar_weak = bar.as_weak();
        let wb_weak = workbench.as_weak();
        let ab_weak = about.as_weak();
        let report = report.clone();
        let opts = opts.clone();
        slint::Timer::single_shot(Duration::from_millis(300), move || {
            let Some(bar) = bar_weak.upgrade() else { return };
            let hwnd = win::hwnd_of(bar.window());
            if let Some(h) = hwnd {
                win::make_tool_window_topmost(h);
            }
            place(&bar_weak, 0, Anchor::Center);
            refresh_info(&bar);
            let mut r = report.borrow_mut();
            r.insert("first_show_ms".into(), (started.elapsed().as_millis() as u64).into());
            if opts.selftest.is_some() {
                if let Some(w) = wb_weak.upgrade() {
                    let _ = w.show();
                }
                if let Some(a) = ab_weak.upgrade() {
                    let _ = a.show();
                }
            }
        });
    }
    if let Some(out) = opts.selftest.clone() {
        let bar_weak = bar.as_weak();
        let wb_weak = workbench.as_weak();
        let ab_weak = about.as_weak();
        let report = report.clone();
        let software = opts.software;
        slint::Timer::single_shot(Duration::from_millis(1800), move || {
            let mut r = report.borrow_mut();
            selftest(&mut r, &bar_weak, &wb_weak, &ab_weak, software);
            let ok = r.get("all_ok").and_then(|v| v.as_bool()).unwrap_or(false);
            let text = serde_json::to_string_pretty(&serde_json::Value::Object(r.clone())).unwrap();
            let _ = std::fs::write(&out, text);
            let _ = slint::quit_event_loop();
            if !ok {
                std::process::exit(1);
            }
        });
    }

    slint::run_event_loop_until_quit().expect("画面を動かせません");
}

/// 30 PC × 18 ツールの表を作る。チェックを押したら数え直す
fn fill_table(workbench: &Workbench) {
    let tools: Vec<SharedString> =
        (1..=TOOL_COUNT).map(|i| SharedString::from(format!("ツール{i:02}"))).collect();
    workbench.set_tools(ModelRc::new(VecModel::from(tools)));
    let rows: Vec<PcRow> = (1..=PC_COUNT)
        .map(|n| PcRow {
            no: n as i32,
            login: SharedString::from(format!("xfa-line{n:02}")),
            pc: SharedString::from(format!("NLM-NGY-2406{n:02}")),
            checks: ModelRc::new(VecModel::from(
                (0..TOOL_COUNT).map(|c| (n + c) % 3 == 0).collect::<Vec<bool>>(),
            )),
        })
        .collect();
    let model = Rc::new(VecModel::from(rows));
    workbench.set_rows(ModelRc::from(model.clone()));
    let wb = workbench.as_weak();
    let count = move |model: &VecModel<PcRow>| -> usize {
        (0..model.row_count())
            .filter_map(|r| model.row_data(r))
            .map(|row| row.checks.iter().filter(|c| *c).count())
            .sum()
    };
    workbench.set_status(SharedString::from(format!(
        "表: {PC_COUNT} 行 × {TOOL_COUNT} 列 / チェック {} 個",
        count(&model)
    )));
    workbench.on_toggled(move |r, c, checked| {
        if let Some(row) = model.row_data(r as usize) {
            row.checks.set_row_data(c as usize, checked);
        }
        if let Some(w) = wb.upgrade() {
            w.set_status(SharedString::from(format!(
                "表: {PC_COUNT} 行 × {TOOL_COUNT} 列 / チェック {} 個 (最後に押した所: {} 行目・{} 列目)",
                count(&model),
                r + 1,
                c + 1
            )));
        }
    });
}

#[derive(Clone, Copy)]
enum Anchor {
    Center,
    BottomLeft,
}

/// 置き場所はモニターの作業領域 (タスクバーを除いた所) で計算する。単位は物理ピクセル
fn place(bar: &slint::Weak<Bar>, monitor: usize, anchor: Anchor) {
    let Some(bar) = bar.upgrade() else { return };
    let Some(hwnd) = win::hwnd_of(bar.window()) else { return };
    if let Some(work) = win::work_area(monitor) {
        let (w, h) = win::window_size(hwnd);
        let margin = (16.0 * win::scale_of(hwnd)) as i32;
        let (x, y) = match anchor {
            Anchor::Center => (work.0 + (work.2 - work.0 - w) / 2, work.1 + (work.3 - work.1 - h) / 2),
            Anchor::BottomLeft => (work.0 + margin, work.3 - h - margin),
        };
        win::move_window(hwnd, x, y);
    }
    refresh_info(&bar);
}

fn refresh_info(bar: &Bar) {
    let scale = bar.window().scale_factor();
    let hwnd = win::hwnd_of(bar.window());
    let dpi = hwnd.map(win::dpi_of).unwrap_or(0);
    bar.set_info(SharedString::from(format!(
        "拡大率 {:.0}% (DPI {dpi}) / 画面 {} 枚 / 試作 {VERSION}",
        scale * 100.0,
        win::monitor_count()
    )));
}

fn selftest(
    r: &mut serde_json::Map<String, serde_json::Value>,
    bar: &slint::Weak<Bar>,
    wb: &slint::Weak<Workbench>,
    ab: &slint::Weak<About>,
    software: bool,
) {
    r.insert("renderer".into(), (if software { "software" } else { "default" }).into());
    let mut checks = serde_json::Map::new();
    let mut all_ok = true;
    let mut check = |name: &str, ok: bool, detail: String| {
        all_ok &= ok;
        checks.insert(name.into(), serde_json::json!({ "ok": ok, "detail": detail }));
    };
    match bar.upgrade().and_then(|b| win::hwnd_of(b.window())) {
        Some(h) => {
            let s = win::styles(h);
            // winit は枠なしの窓でも WS_CAPTION を残し、枠の領域を 0 にして消す。
            // なので「窓の外形と中身 (クライアント領域) の大きさが同じ」で確かめる
            let (ww, wh) = win::window_size(h);
            let (cw, ch) = win::client_size(h);
            check("bar_no_frame", ww == cw && wh == ch,
                  format!("外形 {ww}x{wh} / 中身 {cw}x{ch} / {s:?}"));
            check("bar_topmost", s.topmost, format!("{s:?}"));
            check("bar_not_in_taskbar", s.tool_window && !s.app_window, format!("{s:?}"));
            check("bar_visible", s.visible, format!("{s:?}"));
            let (w, h_) = win::window_size(h);
            check("bar_size", w > 100 && h_ > 20, format!("{w}x{h_} (物理ピクセル)"));
            if let Some(work) = win::work_area(0) {
                let (x, y) = win::window_pos(h);
                let inside = x >= work.0 && y >= work.1 && x + w <= work.2 && y + h_ <= work.3;
                check("bar_inside_work_area", inside, format!("窓 ({x},{y}) 作業領域 {work:?}"));
            }
        }
        None => check("bar_hwnd", false, "HWND を取れない".into()),
    }
    match wb.upgrade() {
        Some(w) => {
            let rows = w.get_rows().row_count();
            let cols = w.get_tools().row_count();
            check("table_size", rows == PC_COUNT && cols == TOOL_COUNT, format!("{rows} 行 × {cols} 列"));
            check("workbench_visible", w.window().is_visible(), String::new());
        }
        None => check("workbench", false, "窓が無い".into()),
    }
    match ab.upgrade() {
        Some(a) => check("about_visible", a.window().is_visible(), "AboutSlint を出す窓".into()),
        None => check("about", false, "窓が無い".into()),
    }
    r.insert("checks".into(), serde_json::Value::Object(checks));
    let mem = win::working_set_mb();
    r.insert("working_set_mb".into(), mem.into());
    r.insert("monitors".into(), (win::monitor_count() as u64).into());
    r.insert("all_ok".into(), all_ok.into());
}

// ---------------------------------------------------------------------------
// Win32 (Windows だけ。ほかの OS では何もしない)
// ---------------------------------------------------------------------------
#[cfg(windows)]
mod win {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::BOOL;

    pub fn hwnd_of(window: &slint::Window) -> Option<HWND> {
        let handle = window.window_handle();
        match handle.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut core::ffi::c_void)),
            _ => None,
        }
    }

    /// タスクバーに出さない (WS_EX_TOOLWINDOW) ・最前面。出し直してタスクバーに反映する
    pub fn make_tool_window_topmost(hwnd: HWND) {
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let ex = (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
            let _ = ShowWindow(hwnd, SW_HIDE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    fn monitors() -> Vec<HMONITOR> {
        unsafe extern "system" fn visit(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
            let list = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
            list.push(m);
            BOOL(1)
        }
        let mut list: Vec<HMONITOR> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(visit), LPARAM(&mut list as *mut _ as isize));
        }
        list
    }

    pub fn monitor_count() -> usize {
        monitors().len()
    }

    /// (left, top, right, bottom) の作業領域 (タスクバーを除いた所)
    pub fn work_area(index: usize) -> Option<(i32, i32, i32, i32)> {
        let list = monitors();
        let m = *list.get(index).or(list.first())?;
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            if !GetMonitorInfoW(m, &mut info).as_bool() {
                return None;
            }
        }
        let w = info.rcWork;
        Some((w.left, w.top, w.right, w.bottom))
    }

    fn rect(hwnd: HWND) -> RECT {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(hwnd, &mut r);
        }
        r
    }

    pub fn window_size(hwnd: HWND) -> (i32, i32) {
        let r = rect(hwnd);
        (r.right - r.left, r.bottom - r.top)
    }

    pub fn window_pos(hwnd: HWND) -> (i32, i32) {
        let r = rect(hwnd);
        (r.left, r.top)
    }

    pub fn client_size(hwnd: HWND) -> (i32, i32) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut r);
        }
        (r.right - r.left, r.bottom - r.top)
    }

    pub fn move_window(hwnd: HWND, x: i32, y: i32) {
        unsafe {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    pub fn dpi_of(hwnd: HWND) -> u32 {
        unsafe { GetDpiForWindow(hwnd) }
    }

    pub fn scale_of(hwnd: HWND) -> f32 {
        let dpi = dpi_of(hwnd);
        if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
    }

    #[derive(Debug)]
    #[allow(dead_code)]
    pub struct Styles {
        pub caption: bool,
        pub thick_frame: bool,
        pub visible: bool,
        pub topmost: bool,
        pub tool_window: bool,
        pub app_window: bool,
    }

    pub fn styles(hwnd: HWND) -> Styles {
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            Styles {
                caption: style & WS_CAPTION.0 == WS_CAPTION.0,
                thick_frame: style & WS_THICKFRAME.0 != 0,
                visible: IsWindowVisible(hwnd).as_bool(),
                topmost: ex & WS_EX_TOPMOST.0 != 0,
                tool_window: ex & WS_EX_TOOLWINDOW.0 != 0,
                app_window: ex & WS_EX_APPWINDOW.0 != 0,
            }
        }
    }

    pub fn working_set_mb() -> f64 {
        let mut c = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        unsafe {
            if GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb).is_err() {
                return -1.0;
            }
        }
        (c.WorkingSetSize as f64 / 1024.0 / 1024.0 * 10.0).round() / 10.0
    }
}

#[cfg(not(windows))]
mod win {
    #[derive(Debug, Clone, Copy)]
    pub struct H;
    #[derive(Debug)]
    pub struct Styles {
        pub caption: bool,
        pub thick_frame: bool,
        pub visible: bool,
        pub topmost: bool,
        pub tool_window: bool,
        pub app_window: bool,
    }
    pub fn hwnd_of(_: &slint::Window) -> Option<H> { None }
    pub fn make_tool_window_topmost(_: H) {}
    pub fn monitor_count() -> usize { 1 }
    pub fn work_area(_: usize) -> Option<(i32, i32, i32, i32)> { None }
    pub fn window_size(_: H) -> (i32, i32) { (0, 0) }
    pub fn window_pos(_: H) -> (i32, i32) { (0, 0) }
    pub fn client_size(_: H) -> (i32, i32) { (0, 0) }
    pub fn move_window(_: H, _: i32, _: i32) {}
    pub fn dpi_of(_: H) -> u32 { 96 }
    pub fn scale_of(_: H) -> f32 { 1.0 }
    pub fn styles(_: H) -> Styles {
        Styles { caption: false, thick_frame: false, visible: false, topmost: false, tool_window: false, app_window: false }
    }
    pub fn working_set_mb() -> f64 { -1.0 }
}
