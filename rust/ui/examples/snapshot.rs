//! 画面を絵にする (確かめ用。配らない)。窓を出さずに Slint の software renderer で描く。
//!   cargo run -p launcher-ui --example snapshot -- <出力フォルダー> [拡大率]
use std::rc::Rc;

use launcher_ui::{sample, BarWindow, ProgressWindow, SettingsWindow};
use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType, TargetPixel};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize};

#[derive(Clone, Copy, Default)]
struct Px(PremultipliedRgbaColor);
impl TargetPixel for Px {
    fn blend(&mut self, c: PremultipliedRgbaColor) {
        let a = (u8::MAX - c.alpha) as u16;
        self.0.red = c.red + ((self.0.red as u16 * a) / 255) as u8;
        self.0.green = c.green + ((self.0.green as u16 * a) / 255) as u8;
        self.0.blue = c.blue + ((self.0.blue as u16 * a) / 255) as u8;
        self.0.alpha = c.alpha + ((self.0.alpha as u16 * a) / 255) as u8;
    }
    fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Px(PremultipliedRgbaColor { red: r, green: g, blue: b, alpha: 255 })
    }
}

struct P(Rc<MinimalSoftwareWindow>);
impl Platform for P {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

fn save(win: &MinimalSoftwareWindow, w: u32, h: u32, path: &std::path::Path) {
    win.set_size(PhysicalSize::new(w, h));
    let mut buf = vec![Px::default(); (w * h) as usize];
    win.request_redraw();
    win.draw_if_needed(|r| { r.render(&mut buf, w as usize); });
    let bytes: Vec<u8> = buf.iter().flat_map(|p| [p.0.red, p.0.green, p.0.blue, 255]).collect();
    let f = std::fs::File::create(path).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&bytes).unwrap();
    println!("{}", path.display());
}

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&out).unwrap();
    let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(P(win.clone()))).unwrap();
    let names: Vec<String> = sample::TOOLS.iter().map(|t| t.1.to_string()).collect();

    for (mode, width) in [("bar4-idle", 1000), ("bar4-running", 1000), ("bar17", 1880), ("bar17", 1000), ("bar-select", 1000)] {
        let bar = BarWindow::new().unwrap();
        let fit = launcher_ui::screen::tools_that_fit(&names, width as f32);
        sample::configure_bar(&bar, mode, fit);
        bar.show().unwrap();
        save(&win, width, 52, &out.join(format!("{mode}_{width}.png")));
        bar.hide().unwrap();
    }
    let p = ProgressWindow::new().unwrap();
    p.set_steps(sample::steps(1));
    p.set_note("データベースを読み込んでいます".into());
    p.set_elapsed("14秒 (最大90秒まで待ちます)".into());
    p.show().unwrap();
    save(&win, 400, 190, &out.join("progress.png"));
    p.hide().unwrap();
    for mode in ["settings-tools", "settings-tools-v1", "settings-pcs", "settings-pcs-scrolled", "settings-local", "settings-records", "settings-password"] {
        let s = SettingsWindow::new().unwrap();
        sample::configure_settings(&s, mode);
        s.show().unwrap();
        save(&win, 1340, 650, &out.join(format!("{mode}.png")));
        s.hide().unwrap();
    }
    // ツールの一覧から選ぶ窓
    let c = launcher_ui::ChooserWindow::new().unwrap();
    c.set_heading("ツールを元に戻す".into());
    c.set_message("前の版に戻すツールを選んでください。\nこの PC だけ戻ります。新しい版で入れたデータは消えません。".into());
    c.set_rows(slint::ModelRc::new(slint::VecModel::from(sample::TOOLS.iter().take(5).enumerate().map(|(i, t)| launcher_ui::ChoiceRow {
        name: t.1.into(), detail: format!("いま: 版 1.{i}.0 → 戻す先: 前の版 (入れ替える前のもの)").into() }).collect::<Vec<_>>())));
    c.set_selected(1);
    c.show().unwrap();
    save(&win, 560, 440, &out.join("chooser.png"));
    c.hide().unwrap();
}
