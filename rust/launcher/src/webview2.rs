//! この PC に WebView2 (窓の版の画面の部品) が入っているか。無い PC ではブラウザ版で動かす。
//! 調べ方は Microsoft の案内どおり (EdgeUpdate のレジストリの `pv`。無い・空・0.0.0.0 なら入っていない)。
//! 読むだけで、入れたり変えたりはしない。

/// 試験のときだけ: `none` で「入っていない」、`yes` で「入っている」ことにする
pub const TEST_ENV: &str = "BTL_TEST_WEBVIEW2";

pub fn installed() -> bool {
    match std::env::var(TEST_ENV).ok().as_deref() {
        Some("none") => false,
        Some("yes") => true,
        _ => real(),
    }
}

#[cfg(not(windows))]
fn real() -> bool {
    true
}

#[cfg(windows)]
fn real() -> bool {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    const ID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    for (root, base) in [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\EdgeUpdate\Clients\"),
        (HKEY_CURRENT_USER, r"Software\Microsoft\EdgeUpdate\Clients\"),
    ] {
        let mut buf = [0u16; 128];
        let mut size = (buf.len() * 2) as u32;
        let r = unsafe {
            RegGetValueW(root, &HSTRING::from(format!("{base}{ID}")), &HSTRING::from("pv"), RRF_RT_REG_SZ, None,
                         Some(buf.as_mut_ptr() as *mut _), Some(&mut size))
        };
        if r.is_ok() {
            let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
            let v = String::from_utf16_lossy(&buf[..n]);
            if !v.trim().is_empty() && v.trim() != "0.0.0.0" {
                return true;
            }
        }
    }
    false
}
