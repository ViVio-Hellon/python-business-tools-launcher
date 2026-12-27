//! 画面の見本のデータ。**PC 名・ログインID・ツール名はすべて作り物** (PC-001 / user-01 など)
use slint::{Color, ModelRc, SharedString, VecModel};

use crate::{BarTool, MatrixTool, PcRow, Step, ToolItem};

fn s(t: &str) -> SharedString {
    t.into()
}

pub const TOOLS: [(&str, &str); 4] =
    [("sample.daily", "日報入力"), ("sample.stock", "在庫照会"), ("sample.quality", "品質記録"), ("sample.drawing", "図面ビューア")];

pub fn bar_tools(running: Option<usize>, busy: Option<usize>) -> ModelRc<BarTool> {
    let v: Vec<BarTool> = TOOLS.iter().enumerate().map(|(i, (id, name))| BarTool {
        app_id: s(id),
        name: s(name),
        state: s(if Some(i) == running { "running" } else if Some(i) == busy { "busy" } else { "idle" }),
    }).collect();
    ModelRc::new(VecModel::from(v))
}

pub fn tool_items() -> ModelRc<ToolItem> {
    let v: Vec<ToolItem> = TOOLS.iter().map(|(id, name)| ToolItem { name: s(name), app_id: s(id), entry: s("start.bat"), present: true }).collect();
    ModelRc::new(VecModel::from(v))
}

pub fn matrix_tools() -> ModelRc<MatrixTool> {
    let colors = [Color::from_rgb_u8(0x3d, 0x7b, 0xd9), Color::from_rgb_u8(0xc9, 0x7a, 0x1e), Color::from_rgb_u8(0x2f, 0x9e, 0x5e), Color::from_rgb_u8(0xc8, 0x4b, 0x4b)];
    let v: Vec<MatrixTool> = TOOLS.iter().enumerate().map(|(i, (_, name))| MatrixTool {
        letter: s(&name.chars().next().unwrap().to_string()),
        color: colors[i],
        name: s(name),
        present: i != 3,
    }).collect();
    ModelRc::new(VecModel::from(v))
}

pub fn pc_rows() -> ModelRc<PcRow> {
    let rows = [
        (1, true, "user-01", "PC-001", [true, true, true, true]),
        (2, false, "user-02", "PC-002", [true, true, false, false]),
        (3, false, "", "PC-003", [false, true, true, false]),
        (4, false, "user-04", "", [false, false, false, false]),
    ];
    let v: Vec<PcRow> = rows.iter().map(|(no, me, login, pc, checks)| PcRow {
        no: *no, me: *me, login: s(login), pc: s(pc), note: s(""),
        checks: ModelRc::new(VecModel::from(checks.to_vec())), enabled: true,
    }).collect();
    ModelRc::new(VecModel::from(v))
}

pub fn steps(active: usize) -> ModelRc<Step> {
    let labels = ["日報入力の起動ファイルを実行する", "日報入力の準備ができるのを待つ", "日報入力の画面を開く"];
    let v: Vec<Step> = labels.iter().enumerate().map(|(i, l)| Step {
        label: s(l),
        state: s(if i < active { "done" } else if i == active { "active" } else { "pending" }),
    }).collect();
    ModelRc::new(VecModel::from(v))
}

pub const FOOTER: &str = "ツール管理マスタ: \\\\server-01\\share\\launcher_ツール管理マスタ.sqlite3\nこの端末 (user-01 / PC-001) は管理番号 1 の行";
