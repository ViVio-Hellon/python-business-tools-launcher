//! プロセス: 起動ファイルのコマンド・起動・生死・子孫・止める。
//!
//! **名前だけでプロセスを止めない** (指示1)。止める前に、PID と**起動時刻**と**実行ファイルの道**が
//! 記録と合うことを確かめる (番号の使い回しで、別のプログラムを止めない)。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// cmd が区切りや指示として読む文字 (Python 版 `paths._CMD_SPECIAL`)
const CMD_SPECIAL: &str = "&|<>^()@,;=%!\"";

/// Windows のコマンドラインの1語にする。**全角の空白も空白として扱う** (Python 版 `paths._quote`)
pub fn quote(arg: &str, always: bool) -> String {
    let needs = always || arg.is_empty() || arg.chars().any(|c| c.is_whitespace() || CMD_SPECIAL.contains(c));
    if needs { format!("\"{}\"", arg.replace('"', "")) } else { arg.to_string() }
}

/// 起動ファイル (bat / vbs / exe) を実行するコマンドライン (Windows)。Python 版 `paths.entry_command` と同じ形:
/// * `.bat` / `.cmd` … `"%COMSPEC%" /d /s /c ""<道>" 引数"`
/// * `.vbs` … `wscript.exe "<道>" 引数`
/// * `.exe` … `"<道>" 引数`
pub fn windows_command_line(path: &str, args: &[String]) -> String {
    let path = path.trim().trim_matches('"').replace('/', "\\");
    let rest: String = args.iter().map(|a| format!(" {}", quote(a, false))).collect();
    let lower = path.to_lowercase();
    if lower.ends_with(".bat") || lower.ends_with(".cmd") {
        let shell = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into());
        format!("{} /d /s /c \"{}{rest}\"", quote(&shell, false), quote(&path, true))
    } else if lower.ends_with(".vbs") {
        format!("wscript.exe {}{rest}", quote(&path, true))
    } else {
        format!("{}{rest}", quote(&path, true))
    }
}

/// 起動ファイルを実行する `Command` を作る。ほかの OS (試験) では `[道, 引数…]`
pub fn entry_command(path: &str, args: &[String]) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let line = windows_command_line(path, args);
        let lower = path.trim().trim_matches('"').to_lowercase();
        let program: OsString = if lower.ends_with(".bat") || lower.ends_with(".cmd") {
            std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into())
        } else if lower.ends_with(".vbs") {
            "wscript.exe".into()
        } else {
            path.trim().trim_matches('"').into()
        };
        let mut cmd = Command::new(program);
        // 実行ファイルの名前のあとを、そのまま渡す (cmd の引用符の決まりを Rust に崩させない)
        let skip = if lower.ends_with(".bat") || lower.ends_with(".cmd") {
            line.find(" /d /s /c ").map(|i| i + 1).unwrap_or(0)
        } else if lower.ends_with(".vbs") {
            "wscript.exe ".len()
        } else {
            quote(path.trim().trim_matches('"'), true).len() + 1
        };
        if skip < line.len() {
            cmd.raw_arg(&line[skip..]);
        }
        cmd
    }
    #[cfg(not(windows))]
    {
        let _: Option<OsString> = None;
        let mut cmd = Command::new(path.trim().trim_matches('"'));
        cmd.args(args);
        cmd
    }
}

/// ランチャー自身の標準入出力のハンドルを、子に**受け継がせない**ようにする。起動の最初に1回呼ぶ。
///
/// Windows では、子を起こすとき「受け継げる印」の付いたハンドルが全部子へ渡る。ランチャーが
/// 誰かのパイプにつながっていると (試験の仕掛けなど)、そのハンドルがツールに渡り、ツールが
/// 動いている間パイプが閉じない (Windows の Actions で試験が止まった)。子に渡す標準入出力は、
/// 子を起こすときに別に用意するので、自分の分は渡さなくてよい。ほかの OS は Rust が自動で防ぐ
pub fn stop_inheriting_std_handles() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT, HANDLE_FLAGS};
        use windows::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
        for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            if let Ok(h) = GetStdHandle(which) {
                if !h.is_invalid() && !h.0.is_null() {
                    let _ = SetHandleInformation(h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));
                }
            }
        }
    }
}

/// 窓を出さず、ランチャーと切り離して起こす (ランチャーが終わってもツールは動き続ける。
/// Job Object の KILL_ON_JOB_CLOSE には入れない: 連携契約 v1 §7)
pub fn detach(cmd: &mut Command) {
    stop_inheriting_std_handles();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
}

/// 起動ファイルを起こす。出力はファイルへ (パイプで受けない: 誰も読まないパイプは詰まってツールが固まる)
pub fn spawn_entry(path: &str, args: &[String], cwd: Option<&Path>, out: &Path, envs: &[(&str, &str)]) -> std::io::Result<Child> {
    let mut cmd = entry_command(path, args);
    if let Some(dir) = cwd.filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::OpenOptions::new().create(true).append(true).open(out)?;
    cmd.stdin(Stdio::null()).stdout(file.try_clone()?).stderr(file);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    detach(&mut cmd);
    cmd.spawn()
}

/// その起動時刻を UNIX 時刻 (秒) にする (Python 版のロックの started_at と比べるため)
pub fn started_epoch(id: &Identity) -> Option<f64> {
    #[cfg(windows)]
    {
        Some(id.started as f64 / 1e7 - 11_644_473_600.0)
    }
    #[cfg(unix)]
    {
        let stat = std::fs::read_to_string("/proc/stat").ok()?;
        let btime: f64 = stat.lines().find_map(|l| l.strip_prefix("btime "))?.trim().parse().ok()?;
        Some(btime + id.started as f64 / 100.0)
    }
}

/// 番号・起動時刻・実行ファイル。**この3つが合って初めて「同じプロセス」**
#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    pub pid: u32,
    /// 起動時刻 (OS ごとの単位。比べるだけに使う)
    pub started: u64,
    pub exe: PathBuf,
}

impl Identity {
    pub fn of(pid: u32) -> Option<Self> {
        Some(Self { pid, started: started_at(pid)?, exe: exe_path(pid).unwrap_or_default() })
    }
    /// いまもその PID が同じプロセスか (起動時刻と実行ファイルの道が合う)
    pub fn still_same(&self) -> bool {
        match Identity::of(self.pid) {
            Some(now) => now.started == self.started && (self.exe.as_os_str().is_empty() || same_path(&now.exe, &self.exe)),
            None => false,
        }
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase().replace('/', "\\") == b.to_string_lossy().to_lowercase().replace('/', "\\")
}

pub fn alive(pid: u32) -> bool {
    started_at(pid).is_some()
}

/// 止める: **記録と同じプロセスのときだけ**。違えば何もしない (真を返さない)
pub fn terminate_verified(identity: &Identity) -> bool {
    if !identity.still_same() {
        return false;
    }
    terminate(identity.pid)
}

/// 窓のアプリに「閉じて」と頼む (× ボタンと同じ。保存の確認を出すなら、それが出る)。
/// 頼めた窓が1つでもあれば真。ほかの OS (試験) では SIGTERM を送る
pub fn close_windows(pid: u32) -> bool {
    if pid == 0 || !alive(pid) {
        return false;
    }
    #[cfg(windows)]
    {
        win::close_windows(pid)
    }
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe { kill(pid as i32, 15) == 0 }
    }
}

/// その番号と子孫のプロセスに、見えている窓 (題名のある最上位の窓) が1つでもあるか。
/// 他のプロセスの窓は見ない。Windows 以外には窓が無いので偽
pub fn has_window_in_tree(root: u32) -> bool {
    if root == 0 || !alive(root) {
        return false;
    }
    #[cfg(windows)]
    {
        let mut pids = vec![root];
        pids.extend(descendants(root));
        win::any_visible_window(&pids)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// そのプロセス**自身**が、見えている窓を出しているか (子が開いたブラウザーの窓は数えない)
pub fn has_own_window(pid: u32) -> bool {
    #[cfg(windows)]
    {
        pid != 0 && win::any_visible_window(&[pid])
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

/// 子孫 (子・孫…)。親の番号から辿る
pub fn descendants(root: u32) -> Vec<u32> {
    let table = parent_table();
    let mut found = Vec::new();
    let mut queue = vec![root];
    while let Some(p) = queue.pop() {
        for (child, parent, _) in &table {
            if *parent == p && *child != root && !found.contains(child) {
                found.push(*child);
                queue.push(*child);
            }
        }
    }
    found
}

// ---- ツールのフォルダーから起動したプロセス (Python 版 `launcher/desktop.py` の processes_in_folder と同じ決まり)
fn norm(path: &str) -> String {
    path.trim().trim_matches('"').replace('\\', "/").trim_end_matches('/').to_lowercase()
}

fn stem(exe: &Path) -> String {
    let name = exe.to_string_lossy().replace('\\', "/").rsplit('/').next().unwrap_or("").to_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').to_string()
}

/// 起動ファイルを動かすだけのもの。これの窓 (「Python が見つかりません」など) は、ツールの窓ではない
pub fn is_shell(exe: &Path) -> bool {
    matches!(stem(exe).as_str(), "cmd" | "wscript" | "cscript" | "conhost" | "sh" | "bash" | "dash")
}

/// コマンドラインでフォルダーのものと見てよい、スクリプトを動かす実行ファイル。これ以外はコマンドラインでは見ない
/// (メモ帳でツールの設定を開いているだけのものを、ツールとして扱わないため)
fn is_script_host(exe: &Path) -> bool {
    is_shell(exe) || matches!(stem(exe).as_str(), "python" | "pythonw" | "py" | "pyw" | "node" | "java" | "javaw")
}

/// 「このフォルダーから起動したプロセス = そのツール」と言える場所か。広すぎる所 (ドライブの直下・Windows・
/// Program Files・利用者のフォルダーの直下など) は使わない。緩めると、無関係なプロセスを止めてしまう
pub fn folder_is_specific(folder: &Path) -> bool {
    let text = norm(&folder.to_string_lossy());
    if text.split('/').filter(|p| !p.is_empty()).count() < 3 {
        return false;
    }
    let mut broad: Vec<String> = ["WINDIR", "SYSTEMROOT", "PROGRAMFILES", "PROGRAMFILES(X86)", "PROGRAMW6432", "PROGRAMDATA", "LOCALAPPDATA",
                                  "APPDATA", "USERPROFILE", "HOME", "PUBLIC", "TEMP", "TMP"].iter().filter_map(|n| std::env::var(n).ok()).collect();
    for home in [std::env::var("USERPROFILE"), std::env::var("HOME")].into_iter().flatten() {
        broad.extend(["Desktop", "Documents", "Downloads", "OneDrive"].iter().map(|n| format!("{home}/{n}")));
    }
    broad.extend(["/usr/local/bin", "/usr/local/lib"].map(String::from));
    !broad.iter().any(|b| norm(b) == text)
}

/// そのプロセスは、フォルダーの中のものか (実行ファイルが中か、スクリプトを動かす実行ファイルで、コマンドラインが中を指す)
fn is_from(id: &Identity, wanted: &str) -> bool {
    norm(&id.exe.to_string_lossy()).starts_with(wanted) || (is_script_host(&id.exe) && (norm(&command_line(id.pid)) + "/").contains(wanted))
}

/// ツールが起こした子孫のうち、ツールの一部 (実行ファイルがツールのフォルダーの中・スクリプトを動かすもの)。
/// ツールが開いた**利用者のブラウザーや Excel は入れない** (ツールを止めるときに巻き込まないため)
pub fn own_descendants(root: u32, folder: &Path) -> Vec<Identity> {
    let wanted = norm(&folder.to_string_lossy()) + "/";
    descendants(root).into_iter().filter_map(Identity::of)
        .filter(|i| is_script_host(&i.exe) || (wanted.len() > 1 && norm(&i.exe.to_string_lossy()).starts_with(&wanted))).collect()
}

/// そのポートで待ち受けている、**そのフォルダーから起動した**プロセス。ほかのアプリが同じポートを使っていても取り違えない
pub fn port_server_in(folder: &Path, port: i64) -> Option<Identity> {
    if port <= 0 || !folder_is_specific(folder) {
        return None;
    }
    let wanted = norm(&folder.to_string_lossy()) + "/";
    port_owners(port as u16).into_iter().filter_map(Identity::of).find(|id| is_from(id, &wanted))
}

/// そのフォルダーから起動したプロセス (古い順)。実行ファイルがフォルダーの中か、スクリプトを動かす実行ファイルで
/// コマンドラインがフォルダーの中を指すもの。自分と、自分を起動した親・祖先は入れない
pub fn in_folder(folder: &Path) -> Vec<Identity> {
    if !folder_is_specific(folder) {
        return vec![];
    }
    let wanted = norm(&folder.to_string_lossy()) + "/";
    let mut keep_out = vec![std::process::id()];
    let table = parent_table();
    while let Some((_, parent, _)) = table.iter().find(|(c, _, _)| c == keep_out.last().unwrap()) {
        if keep_out.contains(parent) { break; }
        keep_out.push(*parent);
    }
    let mut found: Vec<Identity> = all_pids().into_iter().filter(|p| *p > 4 && !keep_out.contains(p))
        .filter_map(Identity::of).filter(|id| is_from(id, &wanted)).collect();
    found.sort_by_key(|i| i.started);
    found
}

// ---------------------------------------------------------------------------
#[cfg(unix)]
fn all_pids() -> Vec<u32> {
    std::fs::read_dir("/proc").map(|d| d.flatten().filter_map(|e| e.file_name().to_string_lossy().parse().ok()).collect()).unwrap_or_default()
}

/// 待ち受けているプロセス (`/proc/net/tcp` の LISTEN と、その持ち主)
#[cfg(unix)]
fn port_owners(port: u16) -> Vec<u32> {
    let mut nodes = Vec::new();
    for name in ["tcp", "tcp6"] {
        for line in std::fs::read_to_string(format!("/proc/net/{name}")).unwrap_or_default().lines().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() > 9 && f[3] == "0A" && f[1].ends_with(&format!(":{port:04X}")) {
                nodes.push(format!("socket:[{}]", f[9]));
            }
        }
    }
    if nodes.is_empty() {
        return vec![];
    }
    all_pids().into_iter().filter(|p| {
        std::fs::read_dir(format!("/proc/{p}/fd")).map(|d| d.flatten()
            .any(|e| std::fs::read_link(e.path()).is_ok_and(|l| nodes.iter().any(|n| l.as_os_str() == n.as_str())))).unwrap_or(false)
    }).collect()
}

#[cfg(unix)]
fn command_line(pid: u32) -> String {
    std::fs::read(format!("/proc/{pid}/cmdline")).map(|b| String::from_utf8_lossy(&b).replace('\0', " ")).unwrap_or_default()
}

#[cfg(unix)]
fn started_at(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = stat.rsplit_once(')')?.1;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    if fields.first() == Some(&"Z") {
        return None; // 終わって親の引き取りを待っているだけ
    }
    fields.get(19)?.parse().ok()
}

#[cfg(unix)]
fn exe_path(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(unix)]
fn terminate(pid: u32) -> bool {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    unsafe { kill(pid as i32, 9) == 0 }
}

#[cfg(unix)]
fn parent_table() -> Vec<(u32, u32, u64)> {
    let mut out = Vec::new();
    if let Ok(dir) = std::fs::read_dir("/proc") {
        for e in dir.flatten() {
            let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else { continue };
            let Some((_, rest)) = stat.rsplit_once(')') else { continue };
            let f: Vec<&str> = rest.split_whitespace().collect();
            if f.first() == Some(&"Z") {
                continue;
            }
            if let (Some(pp), Some(st)) = (f.get(1).and_then(|s| s.parse().ok()), f.get(19).and_then(|s| s.parse().ok())) {
                out.push((pid, pp, st));
            }
        }
    }
    out
}

#[cfg(windows)]
mod win {
    use std::path::PathBuf;
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, STILL_ACTIVE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
        PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    };

    fn open(pid: u32, access: windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS) -> Option<HANDLE> {
        unsafe { OpenProcess(access, false, pid).ok() }
    }

    pub fn started_at(pid: u32) -> Option<u64> {
        if pid == 0 {
            return None;
        }
        let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut code = 0u32;
        let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let ok = unsafe {
            GetExitCodeProcess(h, &mut code).is_ok() && GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok()
        };
        unsafe {
            let _ = CloseHandle(h);
        }
        if !ok || code != STILL_ACTIVE.0 as u32 {
            return None;
        }
        Some(((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64)
    }

    pub fn exe_path(pid: u32) -> Option<PathBuf> {
        let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut buf = vec![0u16; 32768];
        let mut size = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut size).is_ok() };
        unsafe {
            let _ = CloseHandle(h);
        }
        ok.then(|| PathBuf::from(String::from_utf16_lossy(&buf[..size as usize])))
    }

    pub fn terminate(pid: u32) -> bool {
        let Some(h) = open(pid, PROCESS_TERMINATE) else { return false };
        let ok = unsafe { TerminateProcess(h, 1).is_ok() };
        unsafe {
            let _ = CloseHandle(h);
        }
        ok
    }

    pub fn any_visible_window(pids: &[u32]) -> bool {
        use windows::Win32::Foundation::{HWND, LPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, GW_OWNER,
        };
        struct Search<'a> {
            pids: &'a [u32],
            found: bool,
        }
        unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
            let s = unsafe { &mut *(data.0 as *mut Search) };
            let mut owner = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
            if s.pids.contains(&owner)
                && unsafe { IsWindowVisible(hwnd) }.as_bool()
                && unsafe { GetWindow(hwnd, GW_OWNER) }.map(|h| h.0.is_null()).unwrap_or(true)
                && unsafe { GetWindowTextLengthW(hwnd) } > 0
            {
                s.found = true;
                return windows::core::BOOL(0);
            }
            windows::core::BOOL(1)
        }
        let mut search = Search { pids, found: false };
        unsafe {
            let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut _ as isize));
        }
        search.found
    }

    pub fn close_windows(pid: u32) -> bool {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
        };
        struct Search {
            pid: u32,
            found: Vec<HWND>,
        }
        unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
            let s = unsafe { &mut *(data.0 as *mut Search) };
            let mut owner = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
            if owner == s.pid && unsafe { IsWindowVisible(hwnd) }.as_bool() {
                s.found.push(hwnd);
            }
            windows::core::BOOL(1)
        }
        let mut search = Search { pid, found: Vec::new() };
        unsafe {
            let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut _ as isize));
            for h in &search.found {
                let _ = PostMessageW(Some(*h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        !search.found.is_empty()
    }

    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(process: *mut std::ffi::c_void, class: u32, info: *mut std::ffi::c_void, len: u32, used: *mut u32) -> i32;
    }

    /// コマンドライン (Windows 8.1 以降)。取れなければ空。wmic・PowerShell を使わないので、それらを禁じている PC でも取れる
    pub fn command_line(pid: u32) -> String {
        const COMMAND_LINE_INFORMATION: u32 = 60;
        let Some(h) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return String::new() };
        // 先頭に UNICODE_STRING (長さ u16・上限 u16・文字の場所) があり、その後ろに文字が続く
        let mut buf = vec![0u64; 8200];
        let bytes = (buf.len() * 8) as u32;
        let mut used = 0u32;
        let status = unsafe { NtQueryInformationProcess(h.0, COMMAND_LINE_INFORMATION, buf.as_mut_ptr().cast(), bytes, &mut used) };
        unsafe {
            let _ = CloseHandle(h);
        }
        if status != 0 {
            return String::new();
        }
        let len = (buf[0] & 0xffff) as usize / 2;
        let (at, base) = (buf[1] as usize, buf.as_ptr() as usize);
        if at < base || at + len * 2 > base + bytes as usize {
            return String::new();
        }
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(at as *const u16, len) })
    }

    #[link(name = "iphlpapi", kind = "raw-dylib")]
    unsafe extern "system" {
        fn GetExtendedTcpTable(table: *mut u32, size: *mut u32, order: i32, family: u32, class: u32, reserved: u32) -> u32;
    }

    /// そのポートで待ち受けているプロセス (IPv4・IPv6)
    pub fn port_owners(port: u16) -> Vec<u32> {
        const LISTENER: u32 = 3; // TCP_TABLE_OWNER_PID_LISTENER
        let mut found = Vec::new();
        // (アドレスの種類, 1行の長さ, ポートの位置, PID の位置)。長さと位置は u32 の数
        for (family, row, port_at, pid_at) in [(2u32, 6usize, 2usize, 5usize), (23, 14, 5, 13)] {
            let mut size = 0u32;
            unsafe { GetExtendedTcpTable(std::ptr::null_mut(), &mut size, 0, family, LISTENER, 0) };
            let mut buf = vec![0u32; size as usize / 4 + 1024];
            size = (buf.len() * 4) as u32;
            if unsafe { GetExtendedTcpTable(buf.as_mut_ptr(), &mut size, 0, family, LISTENER, 0) } != 0 {
                continue;
            }
            for r in buf[1..].chunks_exact(row).take(buf[0] as usize) {
                if u16::from_be((r[port_at] & 0xffff) as u16) == port {
                    found.push(r[pid_at]);
                }
            }
        }
        found
    }

    fn snapshot() -> Vec<(u32, u32, u64)> {
        let mut out = Vec::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            if Process32FirstW(snap, &mut e).is_ok() {
                loop {
                    out.push((e.th32ProcessID, e.th32ParentProcessID, 0));
                    if Process32NextW(snap, &mut e).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
        out
    }

    pub fn all_pids() -> Vec<u32> {
        snapshot().into_iter().map(|(p, _, _)| p).collect()
    }

    pub fn parent_table() -> Vec<(u32, u32, u64)> {
        let out = snapshot();
        // 親の番号は使い回されるので、子が親より後に起動したものだけを親子とみなす
        let times: std::collections::HashMap<u32, u64> =
            out.iter().filter_map(|(p, _, _)| started_at(*p).map(|t| (*p, t))).collect();
        out.into_iter()
            .filter_map(|(p, pp, _)| {
                let t = *times.get(&p)?;
                match times.get(&pp) {
                    Some(pt) if *pt <= t => Some((p, pp, t)),
                    _ => None,
                }
            })
            .collect()
    }
}

#[cfg(windows)]
fn started_at(pid: u32) -> Option<u64> {
    win::started_at(pid)
}
#[cfg(windows)]
fn exe_path(pid: u32) -> Option<PathBuf> {
    win::exe_path(pid)
}
#[cfg(windows)]
fn terminate(pid: u32) -> bool {
    win::terminate(pid)
}
#[cfg(windows)]
fn parent_table() -> Vec<(u32, u32, u64)> {
    win::parent_table()
}
#[cfg(windows)]
fn all_pids() -> Vec<u32> {
    win::all_pids()
}
#[cfg(windows)]
fn port_owners(port: u16) -> Vec<u32> {
    win::port_owners(port)
}
#[cfg(windows)]
fn command_line(pid: u32) -> String {
    win::command_line(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_と同じコマンドライン() {
        std::env::set_var("COMSPEC", "C:\\Windows\\system32\\cmd.exe");
        let folder = "C:\\Users\\x\\Desktop\\Python_Distribution\\コイルライン用\u{3000}包装仕様表示";
        assert_eq!(
            windows_command_line(&format!("{folder}\\stop.bat"), &["--force".into()]),
            format!("C:\\Windows\\system32\\cmd.exe /d /s /c \"\"{folder}\\stop.bat\" --force\"")
        );
        assert_eq!(windows_command_line("C:/T/db/Start.vbs", &[]), "wscript.exe \"C:\\T\\db\\Start.vbs\"");
        assert_eq!(windows_command_line("C:\\Program Files (x86)\\A&B\\a.exe", &["x y".into()]),
                   "\"C:\\Program Files (x86)\\A&B\\a.exe\" \"x y\"");
    }

    #[test]
    fn 同じプロセスか起動時刻で見分ける() {
        let me = Identity::of(std::process::id()).unwrap();
        assert!(me.still_same());
        let other = Identity { started: me.started + 1, ..me.clone() };
        assert!(!other.still_same(), "起動時刻が違えば別のプロセス");
        assert!(!terminate_verified(&other), "別のプロセスは止めない");
    }
}
