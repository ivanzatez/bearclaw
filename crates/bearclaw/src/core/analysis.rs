//! Analysis: a thin layer over [`crate::core::jobs`] for the dashboard's Analysis tab — which
//! scheduled analyses have a fresh, unread report. The "seen" marker (the latest reported run id
//! the user has looked at, per analysis) lives in its **own** file, owned by the dashboard and the
//! web UI, kept apart from the job state that `jobs tick` writes — so the two never race.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::core::harness::Harness;
use crate::core::jobs::{self, Cron, Job, JobState, Run};
use crate::core::{config, tools};
use crate::error::{Error, Result};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Seen {
    pub version: u32,
    /// analysis name → the latest reported run id the user has seen.
    pub seen: BTreeMap<String, String>,
}

/// `$BEARCLAW_ANALYSIS_SEEN_FILE`, else `${XDG_STATE_HOME:-~/.local/state}/bearclaw/analysis-seen.json`.
pub fn seen_path() -> PathBuf {
    if let Some(p) = std::env::var_os("BEARCLAW_ANALYSIS_SEEN_FILE").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    std::env::var_os("XDG_STATE_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            crate::core::tools::home_dir()
                .unwrap_or_default()
                .join(".local/state")
        })
        .join("bearclaw/analysis-seen.json")
}

pub fn load_seen(path: &Path) -> Seen {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Lock, load, change, save — many writers (the dashboard and the web server both ack).
pub fn update_seen<T>(path: &Path, f: impl FnOnce(&mut Seen) -> Result<T>) -> Result<T> {
    use crate::core::tools::PrivateMode;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    let guard = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .private(0o600)
        .open(PathBuf::from(lock))?;
    guard.lock()?;
    let mut seen = load_seen(path);
    let out = f(&mut seen)?;
    seen.version = 1;
    crate::core::brief::write_private(path, &(serde_json::to_string_pretty(&seen)? + "\n"))?;
    Ok(out)
}

/// The newest run of an analysis that has a captured report.
pub fn latest_reported(st: &JobState) -> Option<&Run> {
    st.runs.iter().rev().find(|r| r.report.is_some())
}

/// Whether an analysis has a reported run the user hasn't seen.
pub fn unread(name: &str, st: &JobState, seen: &Seen) -> bool {
    latest_reported(st).is_some_and(|r| seen.seen.get(name) != Some(&r.id))
}

/// Any analysis with an unread report (the Analysis tab shimmers until looked at).
pub fn pinging(jobs: &[Job], seen: &Seen) -> bool {
    jobs.iter()
        .any(|j| unread(&j.name, &jobs::load_state(&j.name), seen))
}

/// Mark every analysis seen up to its latest reported run. Returns whether anything changed.
pub fn ack_all(jobs: &[Job]) -> Result<bool> {
    update_seen(&seen_path(), |s| {
        let mut changed = false;
        for j in jobs {
            if let Some(r) = latest_reported(&jobs::load_state(&j.name))
                && s.seen.get(&j.name) != Some(&r.id)
            {
                s.seen.insert(j.name.clone(), r.id.clone());
                changed = true;
            }
        }
        Ok(changed)
    })
}

// --- editing an analysis (the dashboard's config form writes through here) ------------------

/// How often an analysis runs, for the simple schedule picker (cron stays under the hood).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
}

fn single_num(s: &str) -> Option<u32> {
    let t = s.trim();
    (!t.is_empty() && t.chars().all(|c| c.is_ascii_digit()))
        .then(|| t.parse().ok())
        .flatten()
}

/// Build a 5-field cron from the simple picker: `minute hour …`. `day` is the weekday (0=Sun..6)
/// for Weekly or the day-of-month (1..31) for Monthly; it is ignored for Daily.
pub fn build_cron(freq: Freq, day: u32, hour: u32, minute: u32) -> String {
    match freq {
        Freq::Daily => format!("{minute} {hour} * * *"),
        Freq::Weekly => format!("{minute} {hour} * * {day}"),
        Freq::Monthly => format!("{minute} {hour} {day} * *"),
    }
}

/// Read a cron back into the simple picker, when it fits: `(freq, day, hour, minute)`. `None` for a
/// custom schedule (steps, ranges, lists, several days) — the form then shows the raw cron instead.
pub fn parse_simple(cron: &str) -> Option<(Freq, u32, u32, u32)> {
    let f: Vec<&str> = cron.split_whitespace().collect();
    if f.len() != 5 {
        return None;
    }
    let minute = single_num(f[0]).filter(|&m| m < 60)?;
    let hour = single_num(f[1]).filter(|&h| h < 24)?;
    if f[3] != "*" {
        return None;
    }
    match (f[2], f[4]) {
        ("*", "*") => Some((Freq::Daily, 0, hour, minute)),
        ("*", dow) => single_num(dow)
            .filter(|&d| d < 7)
            .map(|d| (Freq::Weekly, d, hour, minute)),
        (dom, "*") => single_num(dom)
            .filter(|&d| (1..=31).contains(&d))
            .map(|d| (Freq::Monthly, d, hour, minute)),
        _ => None,
    }
}

/// `~/.config/bearclaw/analyses/` (beside the config), where an analysis's prompt file lives.
pub fn analyses_dir() -> PathBuf {
    config::path()
        .parent()
        .map(|p| p.join("analyses"))
        .unwrap_or_else(|| PathBuf::from("analyses"))
}

/// The default prompt file for an analysis, tildified for the config (`~/.config/bearclaw/analyses/<name>.md`).
pub fn default_prompt_file(name: &str) -> String {
    tools::tildify(
        &analyses_dir()
            .join(format!("{name}.md"))
            .display()
            .to_string(),
    )
}

/// Everything the config form (or `bearclaw analysis save`) sets for one analysis.
pub struct SaveSpec {
    pub name: String,
    /// A 5-field cron (build it with [`build_cron`]).
    pub schedule: String,
    pub dir: String,
    /// Which coding agent runs the analysis.
    pub harness: Harness,
    pub model: Option<String>,
    pub enabled: bool,
    /// The prompt text to write to the prompt file; `None` leaves the file as it is (create empty if missing).
    pub prompt: Option<String>,
}

/// Is `cmd` one of the unattended launchers bearclaw itself writes for an analysis (so changing the
/// harness may replace it), as opposed to a launcher the user set by hand (which is left alone)?
fn is_default_command(cmd: Option<&str>) -> bool {
    let Some(cmd) = cmd.map(str::trim) else {
        return true; // no command yet — a new analysis gets the harness's default
    };
    Harness::ALL.iter().any(|h| h.unattended_command() == cmd)
}

fn write_prompt(prompt_file: &str, text: Option<&str>) -> Result<()> {
    let path = PathBuf::from(tools::expand_tilde(prompt_file));
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    match text {
        Some(t) => std::fs::write(&path, t)?,
        None if !path.exists() => std::fs::write(&path, "")?,
        None => {}
    }
    Ok(())
}

/// Create or update an analysis (a job under `jobs` in the config). Preserves any keys the form
/// doesn't own (`command`, `keep`, `harness`); a new analysis gets the unattended launcher. Writes
/// the prompt file too. Then the next `jobs tick` picks up the change.
pub fn save(spec: &SaveSpec) -> Result<()> {
    if !jobs::valid_name(&spec.name) {
        return Err(Error::Other(
            "a name is 1-40 of letters, digits, - or _".into(),
        ));
    }
    Cron::parse(&spec.schedule).map_err(Error::Other)?;
    if spec.dir.trim().is_empty() {
        return Err(Error::Other("a directory is required".into()));
    }
    let loaded = config::load();
    let mut job = config::get_path(&loaded.raw, &format!("jobs.{}", spec.name))
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let o = job.as_object_mut().expect("object");
    o.insert("schedule".into(), json!(spec.schedule));
    o.insert("dir".into(), json!(spec.dir.trim()));
    // Standardise on a prompt file; keep an existing one's path so its content is not orphaned.
    let prompt_file = o
        .get("promptFile")
        .and_then(|v| v.as_str())
        .map(String::from)
        .unwrap_or_else(|| default_prompt_file(&spec.name));
    o.insert("promptFile".into(), json!(prompt_file));
    o.remove("prompt");
    match spec.model.as_deref().map(str::trim) {
        Some(m) if !m.is_empty() => {
            o.insert("model".into(), json!(m));
        }
        _ => {
            o.remove("model");
        }
    }
    o.insert("enabled".into(), json!(spec.enabled));
    // Record the harness (Claude is the default, so it is left implicit — existing analyses stay
    // untouched). `jobs tick` reads this to spawn the right agent.
    match spec.harness {
        Harness::Claude => {
            o.remove("harness");
        }
        h => {
            o.insert("harness".into(), json!(h.id()));
        }
    }
    // An analysis runs unattended: it needs a launcher that won't stop on a permission/approval
    // prompt. Pick the one for this harness, but never clobber a command the user set by hand.
    let cur = o.get("command").and_then(Value::as_str).map(String::from);
    if is_default_command(cur.as_deref()) {
        o.insert("command".into(), json!(spec.harness.unattended_command()));
    }
    write_prompt(&prompt_file, spec.prompt.as_deref())?;
    config::patch(&format!("jobs.{}", spec.name), Value::Object(o.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::jobs::{JobState, Run};

    fn reported(id: &str) -> Run {
        Run {
            id: id.into(),
            outcome: "spawned".into(),
            report: Some("findings".into()),
            ..Default::default()
        }
    }

    #[test]
    fn unread_until_the_latest_reported_run_is_seen() {
        let mut st = JobState::default();
        let mut seen = Seen::default();
        assert!(!unread("a", &st, &seen)); // nothing reported yet
        st.runs.push(Run {
            id: "r1".into(),
            outcome: "spawned".into(),
            ..Default::default()
        });
        assert!(!unread("a", &st, &seen)); // a run, but no report
        st.runs.push(reported("r2"));
        assert!(unread("a", &st, &seen));
        assert_eq!(latest_reported(&st).unwrap().id, "r2");
        seen.seen.insert("a".into(), "r2".into());
        assert!(!unread("a", &st, &seen));
        // A newer reported run makes it unread again.
        st.runs.push(reported("r3"));
        assert!(unread("a", &st, &seen));
    }

    #[test]
    fn harness_defaults_are_recognised_but_custom_launchers_are_kept() {
        // bearclaw's own unattended launchers — replaceable when the harness changes.
        assert!(is_default_command(None));
        assert!(is_default_command(Some(
            "claude --dangerously-skip-permissions"
        )));
        assert!(is_default_command(Some(
            "  codex --dangerously-bypass-approvals-and-sandbox  "
        )));
        // A launcher the user set by hand — never clobbered.
        assert!(!is_default_command(Some("claude --model opus")));
        assert!(!is_default_command(Some("my-codex-wrapper")));
        // Each harness maps to a launcher that won't stop on a prompt.
        assert_eq!(
            Harness::Codex.unattended_command(),
            "codex --dangerously-bypass-approvals-and-sandbox"
        );
    }

    #[test]
    fn cron_round_trips_through_the_simple_picker() {
        assert_eq!(build_cron(Freq::Daily, 0, 10, 0), "0 10 * * *");
        assert_eq!(build_cron(Freq::Weekly, 1, 10, 0), "0 10 * * 1");
        assert_eq!(build_cron(Freq::Monthly, 15, 9, 30), "30 9 15 * *");
        assert_eq!(parse_simple("0 10 * * *"), Some((Freq::Daily, 0, 10, 0)));
        assert_eq!(parse_simple("0 10 * * 1"), Some((Freq::Weekly, 1, 10, 0)));
        assert_eq!(
            parse_simple("30 9 15 * *"),
            Some((Freq::Monthly, 15, 9, 30))
        );
        // Custom schedules don't fit the picker.
        assert_eq!(parse_simple("*/15 9-17 * * 1-5"), None);
        assert_eq!(parse_simple("0 10 1 jan *"), None);
        assert_eq!(parse_simple("0 10 * * 1,3"), None);
        assert_eq!(parse_simple("nonsense"), None);
    }

    #[test]
    fn seen_round_trips_through_its_locked_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("analysis-seen.json");
        update_seen(&p, |s| {
            s.seen
                .insert("report-health".into(), "20261130-0800".into());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            load_seen(&p).seen.get("report-health").map(String::as_str),
            Some("20261130-0800")
        );
    }
}
