//! `bearclaw remind …` — reminders with an optional link and an optional due time. Claw schedules
//! them; you (and the web server) read and change them. Global state, not tied to a session.

use chrono::Local;

use crate::core::reminders::{self, Reminder};
use crate::core::todo::{TEXT_MAX, one_line};
use crate::error::{Error, Result};

#[derive(clap::Subcommand, Debug, Clone)]
pub enum RemindAction {
    /// List the reminders (the default): due first, then upcoming, then undated
    List {
        #[arg(long)]
        json: bool,
    },
    /// Add a reminder
    Add {
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        /// When it falls due: +2h, 30m, tomorrow 9:00, 2026-12-02, "2026-12-02 14:30" (omit for none)
        #[arg(long)]
        at: Option<String>,
        /// A link to open from it (a Productive task, a PR, …)
        #[arg(long, visible_alias = "task")]
        link: Option<String>,
    },
    /// Mark a reminder done
    Done { id: u64 },
    /// Push a reminder's due time back: --for 1h / 3h / tomorrow, or --until <when>
    Snooze {
        id: u64,
        /// How long from now: 1h, 3h, 30m, 2d, 1w
        #[arg(long = "for")]
        for_: Option<String>,
        /// An absolute time: tomorrow 9:00, 2026-12-02, "2026-12-02 14:30"
        #[arg(long)]
        until: Option<String>,
    },
    /// Remove a reminder
    Rm { id: u64 },
    /// Acknowledge everything due right now (stop the ping); the reminders stay
    Ack,
}

fn mark(r: &Reminder, now_ms: i64) -> &'static str {
    if r.done {
        "✓"
    } else if r.is_due(now_ms) {
        "⏰"
    } else if r.due_ms.is_some() {
        "○"
    } else {
        "·"
    }
}

/// The reminder's text, one line and not empty — and its link has to be a web link.
fn checked(text: &[String], link: Option<&str>) -> Result<String> {
    let line = one_line(&text.join(" "), TEXT_MAX);
    if line.is_empty() {
        return Err(Error::Other("the reminder needs some text".into()));
    }
    if let Some(l) = link
        && !reminders::link_ok(l)
    {
        return Err(Error::Other(format!(
            "--link must be an http(s) link: {l:?}"
        )));
    }
    Ok(line)
}

/// Turn `--for`/`--until` into an absolute due time (exactly one is required).
fn snooze_until(for_: Option<&str>, until: Option<&str>) -> Result<i64> {
    match (for_, until) {
        (Some(_), Some(_)) => Err(Error::Other(
            "pass either --for or --until, not both".into(),
        )),
        (Some(d), None) => {
            let ms = reminders::parse_duration_ms(d).ok_or_else(|| {
                Error::Other(format!("--for wants a duration like 1h or 30m: {d:?}"))
            })?;
            Ok(chrono::Utc::now().timestamp_millis() + ms)
        }
        (None, Some(u)) => reminders::parse_due(u, Local::now()),
        (None, None) => Err(Error::Other(
            "snooze needs --for <dur> or --until <when>".into(),
        )),
    }
}

pub fn run_remind(action: Option<RemindAction>) -> Result<()> {
    let path = reminders::path();
    match action.unwrap_or(RemindAction::List { json: false }) {
        RemindAction::List { json } => {
            let r = reminders::load(&path)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
                return Ok(());
            }
            let now = chrono::Utc::now().timestamp_millis();
            for &i in &r.order(now) {
                let it = &r.items[i];
                let when = it
                    .due_ms
                    .map(|d| {
                        if it.done {
                            format!("  ⟐ {}", reminders::due_clock(d))
                        } else {
                            format!(
                                "  ⟐ {} ({})",
                                reminders::due_label(d, now),
                                reminders::due_clock(d)
                            )
                        }
                    })
                    .unwrap_or_default();
                let link = it
                    .link
                    .as_deref()
                    .map(|u| format!("  ↗ {u}"))
                    .unwrap_or_default();
                println!("{} #{} {}{when}{link}", mark(it, now), it.id, it.text);
            }
            Ok(())
        }
        RemindAction::Add { text, at, link } => {
            let line = checked(&text, link.as_deref())?;
            let due = at
                .as_deref()
                .map(|s| reminders::parse_due(s, Local::now()))
                .transpose()?;
            let id = reminders::update(&path, |r| Ok(r.add(&line, link.as_deref(), due)))?;
            println!("#{id}");
            Ok(())
        }
        RemindAction::Done { id } => reminders::update(&path, |r| r.done(id)),
        RemindAction::Snooze { id, for_, until } => {
            let when = snooze_until(for_.as_deref(), until.as_deref())?;
            reminders::update(&path, |r| r.snooze(id, when))
        }
        RemindAction::Rm { id } => reminders::update(&path, |r| r.remove(id)),
        RemindAction::Ack => {
            let now = chrono::Utc::now().timestamp_millis();
            reminders::update(&path, |r| {
                r.ack_due(now);
                Ok(())
            })
        }
    }
}
