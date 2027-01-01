//! Windows の窓まわり (Slint だけではできないこと)。ほかの OS では何もしない。
//! * 設定画面・小さな窓を**バーの子の窓**にする (Windows は子の窓をいつも持ち主より上に描く。いまの Python 版と同じ)
//! * バーをタスクバーに出さない (C0 の試作で確かめた形)
//! * ファイル・フォルダーを選ぶ窓、フォルダーをエクスプローラーで開く
use std::path::PathBuf;

use slint::ComponentHandle;

#[cfg(windows)]
fn hwnd_of(w: &slint::Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let h = w.window_handle();
    match h.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(windows::Win32::Foundation::HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// `child` を `owner` の子の窓にする (いつも owner より上に描かれ、owner を最小化すると一緒に隠れる)
pub fn set_owner(child: &slint::Window, owner: &slint::Window) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, GWLP_HWNDPARENT};
        if let (Some(c), Some(o)) = (hwnd_of(child), hwnd_of(owner)) {
            SetWindowLongPtrW(c, GWLP_HWNDPARENT, o.0 as isize);
        }
    }
    #[cfg(not(windows))]
    let _ = (child, owner);
}

/// タスクバーに出さない (道具の窓にする)
pub fn hide_from_taskbar(w: &slint::Window) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW};
        if let Some(h) = hwnd_of(w) {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize));
        }
    }
    #[cfg(not(windows))]
    let _ = w;
}

/// 窓を前に出す
pub fn raise(w: &slint::Window) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_RESTORE};
        if let Some(h) = hwnd_of(w) {
            let _ = ShowWindow(h, SW_RESTORE);
            let _ = SetForegroundWindow(h);
        }
    }
    #[cfg(not(windows))]
    let _ = w;
}

/// 窓の外枠を含めた高さ (物理の画素)。分からなければ中身の高さ + 32
pub fn outer_height(w: &slint::Window) -> i32 {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
        if let Some(h) = hwnd_of(w) {
            let mut r = RECT::default();
            if GetWindowRect(h, &mut r).is_ok() {
                return r.bottom - r.top;
            }
        }
    }
    w.size().height as i32 + 32
}

/// 起動ファイル (bat / vbs / exe) を選ぶ。選ばなければ None
pub fn pick_entry_file(owner: Option<&slint::Window>, start_dir: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    unsafe {
        use windows::core::PWSTR;
        use windows::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
        let filter: Vec<u16> = "起動ファイル (*.bat;*.vbs;*.exe)\0*.bat;*.vbs;*.exe\0すべてのファイル\0*.*\0\0".encode_utf16().collect();
        let dir: Vec<u16> = start_dir.encode_utf16().chain(std::iter::once(0)).collect();
        let title: Vec<u16> = "起動ファイルを選ぶ".encode_utf16().chain(std::iter::once(0)).collect();
        let mut buf = vec![0u16; 4096];
        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: owner.and_then(hwnd_of).unwrap_or_default(),
            lpstrFilter: windows::core::PCWSTR(filter.as_ptr()),
            lpstrFile: PWSTR(buf.as_mut_ptr()),
            nMaxFile: buf.len() as u32,
            lpstrInitialDir: windows::core::PCWSTR(dir.as_ptr()),
            lpstrTitle: windows::core::PCWSTR(title.as_ptr()),
            Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
            ..Default::default()
        };
        if GetOpenFileNameW(&mut ofn).as_bool() {
            let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
            return Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, start_dir);
        None
    }
}

/// 入れ替えるツールの zip を選ぶ
pub fn pick_zip(owner: Option<&slint::Window>, start_dir: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    unsafe {
        use windows::core::PWSTR;
        use windows::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
        let filter: Vec<u16> = "ツールの zip (*.zip)\0*.zip\0\0".encode_utf16().collect();
        let dir: Vec<u16> = start_dir.encode_utf16().chain(std::iter::once(0)).collect();
        let mut buf = vec![0u16; 4096];
        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: owner.and_then(hwnd_of).unwrap_or_default(),
            lpstrFilter: windows::core::PCWSTR(filter.as_ptr()),
            lpstrFile: PWSTR(buf.as_mut_ptr()),
            nMaxFile: buf.len() as u32,
            lpstrInitialDir: windows::core::PCWSTR(dir.as_ptr()),
            Flags: OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
            ..Default::default()
        };
        if GetOpenFileNameW(&mut ofn).as_bool() {
            let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
            return Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, start_dir);
        None
    }
}

/// マスタのファイル (.sqlite3 / .sqlite / .db) を選ぶ
pub fn pick_master_file(owner: Option<&slint::Window>, start_dir: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    unsafe {
        use windows::core::PWSTR;
        use windows::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
        let filter: Vec<u16> = "ツール管理マスタ (*.sqlite3;*.sqlite;*.db)\0*.sqlite3;*.sqlite;*.db\0\0".encode_utf16().collect();
        let dir: Vec<u16> = start_dir.encode_utf16().chain(std::iter::once(0)).collect();
        let mut buf = vec![0u16; 4096];
        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: owner.and_then(hwnd_of).unwrap_or_default(),
            lpstrFilter: windows::core::PCWSTR(filter.as_ptr()),
            lpstrFile: PWSTR(buf.as_mut_ptr()),
            nMaxFile: buf.len() as u32,
            lpstrInitialDir: windows::core::PCWSTR(dir.as_ptr()),
            Flags: OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
            ..Default::default()
        };
        if GetOpenFileNameW(&mut ofn).as_bool() {
            let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
            return Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, start_dir);
        None
    }
}

/// フォルダーを選ぶ
pub fn pick_folder(owner: Option<&slint::Window>, title: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::Shell::{SHBrowseForFolderW, SHGetPathFromIDListW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW};
        let t: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let info = BROWSEINFOW {
            hwndOwner: owner.and_then(hwnd_of).unwrap_or_default(),
            lpszTitle: windows::core::PCWSTR(t.as_ptr()),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
            ..Default::default()
        };
        let pidl = SHBrowseForFolderW(&info);
        if pidl.is_null() {
            return None;
        }
        let mut buf = [0u16; 260];
        if SHGetPathFromIDListW(pidl, &mut buf).as_bool() {
            let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
            return Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, title);
        None
    }
}

/// フォルダーをエクスプローラーで開く (画面からファイルを受け取るのではなく、その場所を見せるだけ)
pub fn open_folder(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let r = ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(path.as_os_str()), None, None, SW_SHOWNORMAL);
        return r.0 as isize > 32;
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

pub fn window<T: ComponentHandle>(c: &T) -> &slint::Window {
    c.window()
}

/// ショートカット (.lnk) の行き先。読めなければ None
pub fn shortcut_target(lnk: &std::path::Path) -> Option<PathBuf> {
    #[cfg(windows)]
    unsafe {
        use windows::core::{Interface, HSTRING};
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ};
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
        if len == 0 { return None; }
        return Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
    }
    #[cfg(not(windows))]
    {
        let _ = lnk;
        None
    }
}

/// Windows の標準の確かめの窓。yes_no なら「はい」で 1、「いいえ」で 0。そうでなければ OK で 0
pub fn message_box(title: &str, text: &str, yes_no: bool) -> i32 {
    #[cfg(windows)]
    unsafe {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONQUESTION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO};
        let style = if yes_no { MB_YESNO | MB_ICONQUESTION } else { MB_OK } | MB_TOPMOST | MB_SETFOREGROUND;
        let r = MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), style);
        return if yes_no { if r == IDYES { 1 } else { 0 } } else { 0 };
    }
    #[cfg(not(windows))]
    {
        let _ = (title, text, yes_no);
        0
    }
}

/// ショートカット (.lnk) の行き先を書き換える (段階D の入れ替え・戻し)
pub fn set_shortcut_target(lnk: &std::path::Path, target: &std::path::Path) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::core::{Interface, HSTRING};
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READWRITE};
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return false };
        let Ok(file) = link.cast::<IPersistFile>() else { return false };
        if lnk.exists() && file.Load(&HSTRING::from(lnk.as_os_str()), STGM_READWRITE).is_err() { return false; }
        if link.SetPath(&HSTRING::from(target.as_os_str())).is_err() { return false; }
        if let Some(d) = target.parent() { let _ = link.SetWorkingDirectory(&HSTRING::from(d.as_os_str())); }
        return file.Save(&HSTRING::from(lnk.as_os_str()), true).is_ok();
    }
    #[cfg(not(windows))]
    {
        let _ = (lnk, target);
        false
    }
}
