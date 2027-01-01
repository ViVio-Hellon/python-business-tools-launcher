//! 画面の見本のデータ。**PC 名・ログインID・ツール名はすべて作り物** (PC-001 / user-01 など)
use slint::{Color, ModelRc, SharedString, VecModel};

use crate::{BarTool, Mark, MatrixTool, PcRow, Step, ToolDetail, ToolItem};

fn s(t: &str) -> SharedString {
    t.into()
}

pub const TOOLS: [(&str, &str); 17] = [
    ("sample.daily", "日報入力"), ("sample.stock", "在庫照会"), ("sample.quality", "品質記録"), ("sample.drawing", "図面ビューア"),
    ("sample.coil", "コイル計算"), ("sample.pack", "包装仕様"), ("sample.board", "日報看板"), ("sample.photo", "写真整理"),
    ("sample.excel", "Excel変換"), ("sample.files", "ファイル一覧"), ("sample.input", "入力収集"), ("sample.db", "DBビューア"),
    ("sample.graph", "全ライングラフ"), ("sample.label", "ラベル印刷"), ("sample.plan", "生産計画"), ("sample.check", "点検表"),
    ("sample.manual", "作業手順書"),
];

pub fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

pub fn bar_tool(i: usize, state: &str) -> BarTool {
    BarTool { app_id: s(TOOLS[i].0), name: s(TOOLS[i].1), state: s(state) }
}

/// n 個のツール。running / busy の番号は状態を変える
pub fn bar_tools_n(n: usize, running: &[usize], busy: &[usize]) -> Vec<BarTool> {
    (0..n).map(|i| bar_tool(i, if running.contains(&i) { "running" } else if busy.contains(&i) { "busy" } else { "idle" })).collect()
}

pub fn bar_tools(running: Option<usize>, busy: Option<usize>) -> ModelRc<BarTool> {
    model(bar_tools_n(4, &running.into_iter().collect::<Vec<_>>(), &busy.into_iter().collect::<Vec<_>>()))
}

pub fn tool_items(n: usize) -> ModelRc<ToolItem> {
    model((0..n).map(|i| ToolItem {
        name: s(TOOLS[i].1), app_id: s(TOOLS[i].0), entry: s(if i == 12 { "exe" } else if i % 5 == 3 { "Start.vbs" } else { "start.bat" }),
        present: i != 3, deleted: false, blocked: i == 6,
    }).collect())
}

pub fn detail_legacy() -> ToolDetail {
    ToolDetail {
        name: s("日報入力"), app_id: s("sample.daily"), enabled: true, delete: false,
        start_command: s("%DESKTOP%\\業務ツール\\日報入力\\start.bat"),
        place: s("この端末にあります"), place_ok: true, v1: false, mode: s(""),
        port: s("8733"), start_args: s("--no-browser"), stop_method: 0, ui_mode: 1,
        note: s("起動引数に --no-browser を入れました (画面はランチャー専用の窓に開き、止めるとき閉じます)"),
        hint: s("ヒント: 停止方法は「自動」のままで大丈夫です (［ツール停止］で、ツールに付いている stop.bat を実行して止めます。保存していないものがあればツールが理由を出すので、強制終了するかを選べます)"),
        pcs: s("出すPC: 1 (user-01 / PC-001)、2 (user-02 / PC-002)\n(行の無い PC には、その PC にあるツールを全部出します。変えるときは［PCごとの表示］で)"),
        blocked: false, blocked_text: s(""),
    }
}

pub fn detail_v1() -> ToolDetail {
    ToolDetail {
        name: s("全ライングラフ"), app_id: s("all-lines-graph-analysis"), enabled: true, delete: false,
        start_command: s("\\\\server-01\\share\\tools\\all-lines-graph\\all-lines-graph-analysis.exe"),
        place: s("この端末から届きます"), place_ok: true, v1: true, mode: s("browser"),
        port: s(""), start_args: s(""), stop_method: 0, ui_mode: 0,
        note: s("新方式では、ポートと起動引数は要りません (ランチャーが決まった引数で起動し、ツールが知らせる URL を確かめて開きます)"),
        hint: s(""), pcs: s("出すPC: 1 (user-01 / PC-001)"), blocked: false, blocked_text: s(""),
    }
}

pub fn marks() -> ModelRc<Mark> {
    model(vec![Mark { name: s("日報看板"), text: s("(2026-12-27 09:12 から・user-01 / PC-001)"), app_id: s("sample.board") }])
}

pub fn matrix_tools(n: usize) -> ModelRc<MatrixTool> {
    let colors = [(0x3d, 0x7b, 0xd9), (0xc9, 0x7a, 0x1e), (0x2f, 0x9e, 0x5e), (0xc8, 0x4b, 0x4b), (0x8b, 0x5c, 0xc9), (0x1f, 0x9a, 0xa8)];
    model((0..n).map(|i| {
        let (r, g, b) = colors[i % colors.len()];
        MatrixTool { letter: s(&TOOLS[i].1.chars().next().unwrap().to_string()), color: Color::from_rgb_u8(r, g, b), name: s(TOOLS[i].1), present: i != 3 }
    }).collect())
}

pub fn pc_rows(n: usize, deleted_row: bool) -> ModelRc<PcRow> {
    let rows = [(1, true, "user-01", "PC-001", "事務所"), (2, false, "user-02", "PC-002", "1号ライン"), (3, false, "", "PC-003", "2号ライン"), (4, false, "user-04", "", "")];
    model(rows.iter().enumerate().map(|(ri, (no, me, login, pc, note))| PcRow {
        no: *no, me: *me, login: s(login), pc: s(pc), note: s(note),
        checks: model((0..n).map(|i| (i + ri) % 3 != 0 || ri == 0).collect()),
        enabled: ri != 3, deleted: deleted_row && ri == 2,
    }).collect())
}

pub fn steps(active: usize) -> ModelRc<Step> {
    let labels = ["日報入力の起動ファイルを実行する", "日報入力の準備ができるのを待つ", "日報入力の画面を開く"];
    model(labels.iter().enumerate().map(|(i, l)| Step {
        label: s(l),
        state: s(if i < active { "done" } else if i == active { "active" } else { "pending" }),
    }).collect())
}

pub const FOOTER: &str = "ツール管理マスタ: \\\\server-01\\share\\launcher_ツール管理マスタ.sqlite3\nこの端末 (user-01 / PC-001) は管理番号 1 の行で並べています";

pub const POSITIONS: [&str; 7] = ["画面中央", "左上", "中央上", "右上", "左下", "中央下", "右下"];

/// バーの見本 (mode: bar4-idle / bar4-running / bar17 / bar-select)。ボタンに並べる数は `fit` 個 (残りは ▼)
pub fn configure_bar(w: &crate::BarWindow, mode: &str, fit: usize) {
    w.set_version(concat!("v", env!("CARGO_PKG_VERSION")).into());
    w.set_window_title(concat!("業務ツール統合ランチャー v", env!("CARGO_PKG_VERSION")).into());
    match mode {
        "bar4-running" => {
            let t = bar_tools_n(4, &[1], &[]);
            w.set_tools(model(t[..fit.min(4)].to_vec()));
            w.set_hidden_tools(model(t[fit.min(4)..].to_vec()));
            w.set_state("running".into());
            w.set_status_text("動作中：在庫照会".into());
            w.set_status_full("動作中：在庫照会 (http://127.0.0.1:8741/ ・ 起動して 12 分)".into());
            w.set_running_tools(model(vec![t[1].clone()]));
            w.set_has_detail(true);
        }
        "bar17" => {
            let t = bar_tools_n(17, &[1, 12], &[4]);
            w.set_tools(model(t[..fit.min(17)].to_vec()));
            w.set_hidden_tools(model(t[fit.min(17)..].to_vec()));
            w.set_state("running".into());
            w.set_status_text("動作中：在庫照会、全ライングラフ".into());
            w.set_running_tools(model(vec![t[1].clone(), t[12].clone()]));
        }
        "bar-select" => {
            let t = bar_tools_n(17, &[1], &[]);
            w.set_select_mode(true);
            w.set_all_tools(model(t.clone()));
            w.set_selected_name("在庫照会".into());
            w.set_state("running".into());
            w.set_status_text("動作中：在庫照会".into());
            w.set_running_tools(model(vec![t[1].clone()]));
        }
        _ => {
            w.set_tools(model(bar_tools_n(4, &[], &[])));
        }
    }
}

/// 設定画面の見本 (mode: settings-tools / settings-tools-v1 / settings-pcs / settings-pcs-scrolled / settings-local / settings-records / settings-password)
pub fn configure_settings(w: &crate::SettingsWindow, mode: &str) {
    let n = 17;
    w.set_window_title(concat!("業務ツール統合ランチャー v", env!("CARGO_PKG_VERSION"), " - 設定").into());
    w.set_footer(FOOTER.into());
    w.set_tools_intro("全PCで同じツールの一覧です (ツール管理マスタに書きます)。どのPCに出すかは［PCごとの表示］で決めます。一覧で選ぶと右に詳しい設定が出ます。".into());
    w.set_tools(tool_items(n));
    w.set_detail(if mode == "settings-tools-v1" { detail_v1() } else { detail_legacy() });
    w.set_selected(if mode == "settings-tools-v1" { 12 } else { 0 });
    w.set_has_master(true);
    w.set_marks(marks());
    w.set_matrix_tools(matrix_tools(n));
    w.set_rows(pc_rows(n, mode == "settings-pcs-scrolled"));
    w.set_legend("★ この端末 (user-01 / PC-001) の行はいちばん上・列の下の「なし」= この端末に起動ファイルが無いツール (この端末では出ません)。× で消した行は、保存するまで［元に戻す］で戻せます".into());
    w.set_master_path("\\\\server-01\\share\\launcher_ツール管理マスタ.sqlite3".into());
    w.set_master_note("全 PC で共有 ・ 空欄のとき: 使いません (［設定］の内容で並べます)".into());
    w.set_positions(model(POSITIONS.iter().map(|p| s(p)).collect()));
    w.set_idle_position(0);
    w.set_active_position(4);
    w.set_select_over(12);
    w.set_pc_mode("中板".into());
    w.set_log_dir("\\\\server-01\\share\\logs".into());
    w.set_log_dest("\\\\server-01\\share\\logs\\launcher (ランチャーの設定)".into());
    w.set_dist_state("あります (2026-12-20 に作成・PC-001)".into());
    w.set_dist_folder("\\\\server-01\\share\\業務ツール統合ランチャー\\distribution".into());
    w.set_password_state("既定のパスワードのままです".into());
    w.set_password_default(true);
    let section = match mode {
        "settings-pcs" | "settings-pcs-scrolled" => "pcs",
        "settings-local" => "local",
        "settings-records" => "records",
        "settings-password" => "password",
        _ => "tools",
    };
    w.set_section(section.into());
    if mode == "settings-pcs-scrolled" {
        w.set_matrix_scroll(-560.0);
    }
}
