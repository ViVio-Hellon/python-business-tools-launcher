//! 画面の大きさとバーの置き場所 (Python 版 `ui/geometry.py` と同じ決まり)
pub const SCREEN_MARGIN: i32 = 40;
pub const MIN_WIDTH: i32 = 360;

/// 作業領域 (タスクバーを除いた、いちばん主な画面) の (x, y, 幅, 高さ)。物理の画素
pub fn work_area() -> (i32, i32, i32, i32) {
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

/// ツールのボタン1つの幅の見積もり (論理の画素。15px 太字・左右 18px・間 4px)
pub fn button_width(name: &str) -> f32 {
    let text: f32 = name.chars().map(|c| if c.is_ascii() { 9.0 } else { 15.5 }).sum();
    text + 36.0 + 4.0
}

/// 状態表示の幅 (論理の画素)。いつもは 300 (Python 版と同じ)。狭い画面 (大きい拡大率) では縮める
pub fn status_width(screen_logical_width: f32) -> f32 {
    if screen_logical_width >= 1200.0 { 300.0 } else if screen_logical_width >= 900.0 { 220.0 } else { 150.0 }
}

/// 右側の操作 (ツール停止・詳細・設定・版・終了。すべて出た状態) と余白の幅 (論理の画素)
pub const RIGHT_WIDTH: f32 = 8.0 + 330.0 + 12.0 + 12.0;

/// 画面の幅 (論理の画素) に収まる、ボタンに並べるツールの数。収まらないぶんは［▼］へ (▼ の幅も取る)
pub fn tools_that_fit(names: &[String], screen_logical_width: f32) -> usize {
    let budget = screen_logical_width - SCREEN_MARGIN as f32 - RIGHT_WIDTH - status_width(screen_logical_width) - 12.0;
    let mut used = 0.0;
    for (i, n) in names.iter().enumerate() {
        let w = button_width(n);
        let rest = if i + 1 < names.len() { 44.0 } else { 0.0 };
        if used + w + rest > budget {
            return i;
        }
        used += w;
    }
    names.len()
}

/// バーの置き場所 (Python 版 anchor_position と同じ)。幅・高さ・作業領域から左上の座標
pub fn anchor_position(anchor: &str, w: i32, h: i32, area: (i32, i32, i32, i32), bottom_margin: i32, edge: i32) -> (i32, i32) {
    let (ax, ay, aw, ah) = area;
    let cx = ax + (aw - w) / 2;
    let left = ax + edge;
    let right = ax + aw - w - edge;
    let top = ay + edge;
    let bottom = ay + (ah - h - bottom_margin.max(0)).max(0);
    match anchor {
        "top_left" => (left, top),
        "top_center" => (cx, top),
        "top_right" => (right, top),
        "bottom_left" => (left, bottom),
        "bottom_center" => (cx, bottom),
        "bottom_right" => (right, bottom),
        _ => (cx, ay + (ah - h) / 2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 狭い画面ではボタンを減らす() {
        let names: Vec<String> = (0..17).map(|i| format!("ツール{i:02}")).collect();
        let wide = tools_that_fit(&names, 1920.0);
        let narrow = tools_that_fit(&names, 1024.0);
        let scaled = tools_that_fit(&names, 1024.0 / 1.5);
        assert!(wide > narrow && narrow > scaled, "{wide} {narrow} {scaled}");
        assert_eq!(tools_that_fit(&names[..2], 1920.0), 2);
    }
}
