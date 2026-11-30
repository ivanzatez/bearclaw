//! `bearclaw analysis`: the scheduled analyses (a view over `bearclaw jobs`) with their latest
//! report and whether it is unread. `list` for the dashboard and the web Analysis tab; `ack` marks
//! everything seen (the tab stops shimmering). Scheduling, running and pausing stay on `jobs`.

use chrono::Local;
use serde_json::{Value, json};

use crate::cli::render::ago;
use crate::core::discovery::{self, Session};
use crate::core::jobs::{self, Job, Settings};
use crate::core::{analysis, config};
use crate::error::Result;

#[derive(clap::Subcommand, Debug, Clone)]
pub enum AnalysisAction {
    /// List the analyses with their last report and unread state (the default)
    List {
        #[arg(long)]
        json: bool,
    },
    /// Mark every analysis seen — stop the Analysis tab shimmering
    Ack,
}

fn live_of<'a>(rows: &'a [Session], job: &str) -> Vec<&'a Session> {
    rows.iter()
        .filter(|r| r.origin.as_ref().is_some_and(|o| o.job == job))
        .collect()
}

fn analysis_json(j: &Job, st: &jobs::JobState, seen: &analysis::Seen, rows: &[Session]) -> Value {
    let latest = analysis::latest_reported(st);
    let last = st.runs.last();
    let live = live_of(rows, &j.name);
    json!({
        "name": j.name,
        "schedule": j.schedule,
        "scheduleText": j.cron.describe(),
        "enabled": j.enabled,
        "dir": j.dir,
        "nextRun": j.enabled.then(|| j.cron.next(Local::now()).map(|t| t.timestamp_millis())).flatten(),
        "last": last.map(|r| json!({ "id": r.id, "outcome": r.outcome, "startedAt": r.started_at })),
        "report": latest.map(|r| json!({ "runId": r.id, "text": r.report, "at": r.report_at })),
        "unread": analysis::unread(&j.name, st, seen),
        "live": live.len(),
    })
}

pub fn run(action: Option<AnalysisAction>) -> Result<()> {
    let s = Settings::load();
    let seen = analysis::load_seen(&analysis::seen_path());
    match action.unwrap_or(AnalysisAction::List { json: false }) {
        AnalysisAction::List { json } => {
            let rows = if s.jobs.is_empty() {
                Vec::new()
            } else {
                discovery::discover()
            };
            if json {
                let analyses: Vec<Value> = s
                    .jobs
                    .iter()
                    .map(|j| analysis_json(j, &jobs::load_state(&j.name), &seen, &rows))
                    .collect();
                let unread = s
                    .jobs
                    .iter()
                    .filter(|j| analysis::unread(&j.name, &jobs::load_state(&j.name), &seen))
                    .count();
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &json!({ "analyses": analyses, "unread": unread })
                    )?
                );
                return Ok(());
            }
            if s.jobs.is_empty() {
                println!(
                    "no analyses — add one under `jobs` in {}",
                    config::path().display()
                );
                return Ok(());
            }
            for j in &s.jobs {
                let st = jobs::load_state(&j.name);
                let latest = analysis::latest_reported(&st);
                let mark = if analysis::unread(&j.name, &st, &seen) {
                    "●"
                } else if j.enabled {
                    "○"
                } else {
                    "·"
                };
                let report = latest
                    .and_then(|r| r.report_at)
                    .map(|at| format!("  report {} ago", ago(Some(at))))
                    .unwrap_or_default();
                println!("{mark} {:<24} {}{report}", j.name, j.cron.describe());
            }
            Ok(())
        }
        AnalysisAction::Ack => {
            analysis::ack_all(&s.jobs)?;
            Ok(())
        }
    }
}
