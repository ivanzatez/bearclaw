//! Analysis: a thin layer over [`crate::core::jobs`] for the dashboard's Analysis tab — which
//! scheduled analyses have a fresh, unread report. The "seen" marker (the latest reported run id
//! the user has looked at, per analysis) lives in its **own** file, owned by the dashboard and the
//! web UI, kept apart from the job state that `jobs tick` writes — so the two never race.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::core::jobs::{self, Job, JobState, Run};
use crate::error::Result;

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
