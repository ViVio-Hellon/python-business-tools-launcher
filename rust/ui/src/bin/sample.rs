//! 画面の見本を出す (C5 の確認用。作り物のデータだけ)。
//!   launcher-ui-sample bar-idle | bar-running | settings-tools | settings-pcs | progress
use launcher_ui::{sample, BarWindow, ProgressWindow, SettingsWindow};
use slint::ComponentHandle;

fn main() -> Result<(), slint::PlatformError> {
    let which = std::env::args().nth(1).unwrap_or_else(|| "bar-idle".into());
    match which.as_str() {
        "bar-idle" | "bar-running" => {
            let w = BarWindow::new()?;
            let running = which == "bar-running";
            w.set_tools(sample::bar_tools(running.then_some(1), None));
            if running {
                w.set_state("running".into());
                w.set_status_text("動作中：在庫照会".into());
                w.set_can_stop(true);
                w.set_has_detail(true);
            }
            w.on_quit_clicked(|| { let _ = slint::quit_event_loop(); });
            w.run()
        }
        "settings-with-bar" => {
            // バーと設定画面を重ねない置き方の見本: バーは作業領域のいちばん下、設定画面はその上の残りに収める
            let (wx, wy, ww, wh) = work_area();
            let bar = BarWindow::new()?;
            bar.set_tools(sample::bar_tools(Some(1), None));
            bar.set_state("running".into());
            bar.set_status_text("動作中：在庫照会".into());
            bar.set_can_stop(true);
            let bar_h = 90; // 題の帯を含めたバーの高さ (見本)
            bar.window().set_position(slint::PhysicalPosition::new(wx, wy + wh - bar_h));
            bar.show()?;
            let s = settings()?;
            s.set_section("pcs".into());
            s.window().set_position(slint::PhysicalPosition::new(wx + 10, wy + 4));
            s.window().set_size(slint::PhysicalSize::new((ww - 20) as u32, (wh - bar_h - 44) as u32));
            s.show()?;
            slint::run_event_loop()
        }
        "progress" => {
            let w = ProgressWindow::new()?;
            w.set_steps(sample::steps(1));
            w.set_note("データベースを読み込んでいます".into());
            w.set_elapsed("14秒 (最大90秒まで待ちます)".into());
            w.run()
        }
        _ => {
            let w = settings()?;
            if which == "settings-pcs" {
                w.set_section("pcs".into());
            }
            w.on_cancel_clicked(|| { let _ = slint::quit_event_loop(); });
            w.run()
        }
    }
}

fn settings() -> Result<SettingsWindow, slint::PlatformError> {
    let w = SettingsWindow::new()?;
    w.set_tools(sample::tool_items());
    w.set_matrix_tools(sample::matrix_tools());
    w.set_rows(sample::pc_rows());
    w.set_footer(sample::FOOTER.into());
    w.set_name("日報入力".into());
    w.set_start_command("%DESKTOP%\\業務ツール\\日報入力\\start.bat".into());
    w.set_port("8733".into());
    Ok(w)
}

/// 作業領域 (タスクバーを除いた画面) の (x, y, 幅, 高さ)
fn work_area() -> (i32, i32, i32, i32) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
        let mut r = RECT::default();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() {
            return (r.left, r.top, r.right - r.left, r.bottom - r.top);
        }
    }
    (0, 0, 1024, 728)
}
