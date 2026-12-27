//! 画面の見本を出す (C5 の確認用。作り物のデータだけ。本番のデータには触らない)。
//!   launcher-ui-sample <mode>
//!   bar4-idle / bar4-running / bar17 / bar-select / progress / settings-tools / settings-tools-v1 /
//!   settings-pcs / settings-pcs-scrolled / settings-local / settings-records / settings-password / settings-with-bar
//! 拡大率は環境変数 SLINT_SCALE_FACTOR (1.25 / 1.5) で試す
#![windows_subsystem = "windows"]
use launcher_ui::{sample, BarWindow, ProgressWindow, SettingsWindow};
use slint::ComponentHandle;

fn main() -> Result<(), slint::PlatformError> {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "bar4-idle".into());
    let scale: f32 = std::env::var("SLINT_SCALE_FACTOR").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
    let (wx, wy, ww, wh) = launcher_ui::screen::work_area();
    if mode.starts_with("bar") {
        let w = BarWindow::new()?;
        let n = if mode == "bar17" { 17 } else { 4 };
        let fit = launcher_ui::screen::tools_that_fit(&sample::bar_tools_n(n, &[], &[]).iter().map(|t| t.name.to_string()).collect::<Vec<_>>(), ww as f32 / scale);
        sample::configure_bar(&w, &mode, fit);
        w.set_status_width(launcher_ui::screen::status_width(ww as f32 / scale));
        w.show()?;
        // 大きさが決まってから置く (右端が画面の外に出ないように)
        let weak = w.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(300), move || {
            if let Some(w) = weak.upgrade() {
                let size = w.window().size();
                let x = (wx + (ww - size.width as i32) / 2).clamp(wx, (wx + ww - size.width as i32).max(wx));
                w.window().set_position(slint::PhysicalPosition::new(x, wy + wh / 2 - 40));
            }
        });
        w.on_quit_clicked(|| { let _ = slint::quit_event_loop(); });
        return w.run();
    }
    if mode == "progress" {
        let w = ProgressWindow::new()?;
        w.set_steps(sample::steps(1));
        w.set_note("データベースを読み込んでいます".into());
        w.set_elapsed("14秒 (最大90秒まで待ちます)".into());
        return w.run();
    }
    if mode == "settings-with-bar" {
        let bar = BarWindow::new()?;
        sample::configure_bar(&bar, "bar4-running", 4);
        let bar_h = (52.0 * scale) as i32 + 32;
        bar.window().set_position(slint::PhysicalPosition::new(wx, wy + wh - bar_h));
        bar.show()?;
        let s = SettingsWindow::new()?;
        sample::configure_settings(&s, "settings-pcs");
        s.window().set_position(slint::PhysicalPosition::new(wx + 10, wy + 4));
        s.window().set_size(slint::PhysicalSize::new((ww - 20) as u32, (wh - bar_h - 44) as u32));
        s.show()?;
        return slint::run_event_loop();
    }
    let s = SettingsWindow::new()?;
    sample::configure_settings(&s, &mode);
    s.window().set_position(slint::PhysicalPosition::new(wx + 10, wy + 4));
    s.window().set_size(slint::PhysicalSize::new((ww - 20).min((1340.0 * scale) as i32) as u32, (wh - 110).min((650.0 * scale) as i32) as u32));
    s.on_cancel_clicked(|| { let _ = slint::quit_event_loop(); });
    s.run()
}
