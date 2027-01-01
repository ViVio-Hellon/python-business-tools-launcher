//! 試験だけ: 契約 v1 の偽ツールの EXE。隣の `fake_tool.cfg` (1行目 python、2行目 fake_tool.py、3行目からの引数) のとおりに、
//! contract/fakes/fake_tool.py を動かす。現場の一式には入れない。引数の名前 `--launcher-protocol` を見て「契約 v1 の EXE」と見分けられる。
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() { eprintln!("--launcher-protocol 1 / --status / --stop"); }
    let exe = std::env::current_exe().unwrap();
    let cfg = std::fs::read_to_string(exe.with_file_name("fake_tool.cfg")).expect("fake_tool.cfg");
    let mut l = cfg.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty());
    let mut c = std::process::Command::new(l.next().unwrap());
    c.args(l).args(&args);
    let code = c.status().map(|s| s.code().unwrap_or(1)).unwrap_or(1);
    std::process::exit(code);
}
