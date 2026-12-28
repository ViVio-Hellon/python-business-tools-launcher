//! 登録したツールを、契約の版で振り分けて動かす (C2 + C3 をつなぐ)。
//!
//! * `contract = legacy` → `legacy` (いまと同じ: bat / vbs / exe / Python、入口・health・stop.bat…)
//! * `contract = 1`      → `contract` (EXE を直接・JSON Lines・--status・--stop)
//!
//! 契約に対応していないツールには `--launcher-protocol` を渡さない (連携契約 v1 §2)。
//! 動いているツールの記録 (`running.json`) は、どちらの版も同じ形で残す (旧版も読める)。

use std::time::Duration;

use crate::contract::{self, LaunchResult, Spec, StopKind};
use crate::legacy;
use crate::placement::Placement;
use crate::process::Identity;
use crate::runstate::{self, Running};
use crate::settings::{Contract, Tool};
use crate::trace::{self, Event, Trace};
use crate::Result;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Started {
    pub ok: bool,
    pub adopted: bool,
    pub pid: u32,
    pub url: String,
    pub message: String,
    /// 起動を確かめられなかったが、プロセスは動いたまま (番号)。止めるかを利用者に聞く
    pub still_running: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stopped {
    pub stopped: bool,
    /// 処理中・未保存で断られた (画面は閉じない。強制終了するか利用者に聞く)
    pub refused: bool,
    /// 失敗 (契約 v1 の終了コード 1)。断られたのとは分けて見せる
    pub failed: bool,
    pub reason: String,
    /// どの止め方で止めたか (legacy: launcher_stop.bat / stop.bat / shutdown-api / pid、契約 v1: --stop)
    pub method: String,
}

pub fn start(p: &Placement, t: &Trace, tool: &Tool, timeout: Duration) -> Result<Started> {
    start_with(p, t, tool, timeout, &mut |_| {})
}

/// `start` と同じ。契約 v1 は progress で待つ上限を延ばし (contract::WAITS)、`on_progress` で知らせる
pub fn start_with(p: &Placement, t: &Trace, tool: &Tool, timeout: Duration, on_progress: &mut dyn FnMut(&contract::Waiting)) -> Result<Started> {
    if tool.contract == Contract::Legacy {
        let o = legacy::start(p, t, tool, timeout)?;
        return Ok(Started { ok: o.ok, adopted: o.adopted, pid: o.pid, url: o.url, message: o.message, still_running: 0 });
    }
    let spec = Spec::from_tool(tool);
    t.event(&Event { kind: "起動開始".into(), tool_name: tool.display_name.clone(), app_id: tool.app_id.clone(),
                     detail: format!("{} ({}・契約 v1)", spec.program.display(), spec.mode.as_str()), ..Default::default() });
    let log = legacy::tool_output_log(p, &tool.app_id);
    let waits = contract::Waits { base: timeout, ..contract::WAITS };
    let (result, launched) = contract::launch_with(&spec, waits, Some(&log), on_progress)?;
    let out = match result {
        LaunchResult::Ready { pid, url, version, reused, confirmed } => {
            let id = Identity::of(pid);
            let rec = Running {
                app_id: tool.app_id.clone(),
                display_name: tool.display_name.clone(),
                pid,
                launch_pid: launched.child.id(),
                url: url.clone(),
                app_root: spec.program.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
                start_command: spec.program.to_string_lossy().into_owned(),
                stop_method: "auto".into(),
                started_at: runstate::now_epoch(),
                ui_mode: if spec.mode == contract::Mode::Browser { "browser".into() } else { "app".into() },
                confirmed,
                pid_started: id.as_ref().map(|i| i.started).unwrap_or(0),
                pid_exe: id.map(|i| i.exe.to_string_lossy().into_owned()).unwrap_or_default(),
                contract: "1".into(),
                mode: spec.mode.as_str().into(),
                ..Default::default()
            };
            runstate::put(&p.running_state(), rec)?;
            t.event(&Event { kind: if reused { "起動 (動いていたので引き継いだ)".into() } else { "起動".into() }, result: trace::OK.into(),
                             tool_name: tool.display_name.clone(), app_id: tool.app_id.clone(), tool_version: version, pid,
                             detail: crate::trace::redact(&url), ..Default::default() });
            Started { ok: true, adopted: reused, pid, url, message: "起動しました".into(), still_running: 0 }
        }
        LaunchResult::NoWindow { pid } => {
            let msg = format!("{} 秒待っても ready も窓も出ませんでした (プロセスは動いています: {pid})", timeout.as_secs());
            t.event(&Event { kind: "起動失敗".into(), result: trace::FAILED.into(), tool_name: tool.display_name.clone(),
                             app_id: tool.app_id.clone(), pid, cause: msg.clone(), ..Default::default() });
            Started { ok: false, message: msg, still_running: pid, ..Default::default() }
        }
        other => {
            let msg = match other {
                LaunchResult::Error { code, message } => format!("{message} ({code})"),
                LaunchResult::Exited(code) => format!("ready の前に終わった (終了コード {})", code.map(|c| c.to_string()).unwrap_or("?".into())),
                LaunchResult::Timeout => "待つ時間を過ぎても準備ができた知らせ (ready) が来ない (進み具合の知らせが途切れたか、上限の 300 秒を超えた)".to_string(),
                LaunchResult::Invalid(why) => {
                    // 形の合わない ready で開かない。起動したプロセスは残さない
                    contract::stop_launched(&launched);
                    format!("契約の形に合わない: {why}")
                }
                LaunchResult::Ready { .. } | LaunchResult::NoWindow { .. } => unreachable!(),
            };
            t.event(&Event { kind: "起動失敗".into(), result: trace::FAILED.into(), tool_name: tool.display_name.clone(),
                             app_id: tool.app_id.clone(), cause: msg.clone(), ..Default::default() });
            Started { ok: false, message: msg, ..Default::default() }
        }
    };
    Ok(out)
}

pub fn stop(p: &Placement, t: &Trace, tool: &Tool, force: bool) -> Result<Stopped> {
    if tool.contract == Contract::Legacy {
        let o = legacy::stop(p, t, tool, force)?;
        return Ok(Stopped { stopped: o.stopped, refused: o.refused, failed: !o.stopped && !o.refused, reason: o.message, method: o.method });
    }
    let r = contract::stop(&Spec::from_tool(tool), force);
    let out = Stopped {
        stopped: r.kind == StopKind::Stopped,
        refused: r.kind == StopKind::Refused,
        failed: r.kind == StopKind::Failed,
        reason: r.reason.clone(),
        method: "--stop".into(),
    };
    let (kind, result) = match r.kind {
        StopKind::Stopped => ("停止", trace::OK),
        StopKind::Refused => ("停止を見送り", trace::WARNING),
        StopKind::Failed => ("停止失敗", trace::FAILED),
    };
    if out.stopped {
        runstate::remove(&p.running_state(), &tool.app_id)?;
    }
    t.event(&Event { kind: kind.into(), result: result.into(), tool_name: tool.display_name.clone(), app_id: tool.app_id.clone(),
                     cause: r.reason, ..Default::default() });
    Ok(out)
}

/// 動いているツールを引き継ぐ。契約 v1 は `--status` で聞いて確かめる (前回の URL・PID をそのまま使わない)
pub fn adopt(p: &Placement, tools: &[Tool]) -> Result<Vec<String>> {
    let legacy_tools: Vec<Tool> = tools.iter().filter(|t| t.contract == Contract::Legacy).cloned().collect();
    let mut found: Vec<String> = legacy::adopt(p, &legacy_tools)?.into_iter().map(|a| a.app_id).collect();
    let mut records = runstate::read_all(&p.running_state());
    for tool in tools.iter().filter(|t| t.contract == Contract::V1) {
        let spec = Spec::from_tool(tool);
        match contract::adopt(&spec) {
            Some(s) => {
                let id = Identity::of(s.pid);
                records.insert(tool.app_id.clone(), Running {
                    app_id: tool.app_id.clone(), display_name: tool.display_name.clone(), pid: s.pid, url: s.url,
                    start_command: spec.program.to_string_lossy().into_owned(), stop_method: "auto".into(),
                    started_at: runstate::now_epoch(), ui_mode: if s.mode == "browser" { "browser".into() } else { "app".into() },
                    confirmed: true, pid_started: id.as_ref().map(|i| i.started).unwrap_or(0),
                    pid_exe: id.map(|i| i.exe.to_string_lossy().into_owned()).unwrap_or_default(),
                    contract: "1".into(), mode: s.mode, ..Default::default()
                });
                found.push(tool.app_id.clone());
            }
            None => {
                records.remove(&tool.app_id);
            }
        }
    }
    runstate::write_all(&p.running_state(), &records)?;
    Ok(found)
}
