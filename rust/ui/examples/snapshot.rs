//! 画面を絵にする (確かめ用。配らない)。窓を出さずに Slint の software renderer で描く。
//!   cargo run -p launcher-ui --example snapshot -- <出力フォルダー>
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

    let bar = BarWindow::new().unwrap();
    bar.set_tools(sample::bar_tools(None, None));
    bar.show().unwrap();
    save(&win, 1000, 52, &out.join("bar_idle.png"));
    bar.set_tools(sample::bar_tools(Some(1), None));
    bar.set_state("running".into());
    bar.set_status_text("動作中：在庫照会".into());
    bar.set_can_stop(true);
    bar.set_has_detail(true);
    save(&win, 1000, 52, &out.join("bar_running.png"));
    bar.hide().unwrap();

    let p = ProgressWindow::new().unwrap();
    p.set_steps(sample::steps(1));
    p.set_note("データベースを読み込んでいます".into());
    p.set_elapsed("14秒 (最大90秒まで待ちます)".into());
    p.show().unwrap();
    save(&win, 400, 190, &out.join("progress.png"));
    p.hide().unwrap();

    let s = SettingsWindow::new().unwrap();
    s.set_tools(sample::tool_items());
    s.set_matrix_tools(sample::matrix_tools());
    s.set_rows(sample::pc_rows());
    s.set_footer(sample::FOOTER.into());
    s.set_name("日報入力".into());
    s.set_start_command("%DESKTOP%\\業務ツール\\日報入力\\start.bat".into());
    s.set_port("8733".into());
    s.show().unwrap();
    save(&win, 1004, 650, &out.join("settings_tools.png"));
    s.set_section("pcs".into());
    save(&win, 1004, 650, &out.join("settings_pcs.png"));
}
