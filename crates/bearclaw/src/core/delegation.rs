//! Grouping delegated sessions under the session that started them.
//!
//! `bearclaw delegate` stamps a child with `delegated_from` = the parent's tmux session (or, when
//! the parent had none, its headline — see [`crate::cli::delegate`]). A delegated child is a detail
//! of its parent, not a peer in the list: the views hide it from the top level, put a "⤷ N" count on
//! the parent, and list the children inside the parent. An orphan — a child whose parent is no
//! longer running — stays visible (grouped at the bottom) so the work is never lost.
//!
//! This is the one place the child↔parent match lives for the Rust side; the web mirrors the same
//! rule in `web/ui/src/lib/sessions.ts`. Keep the two in step.

use crate::core::discovery::Session;
use std::path::{Path, PathBuf};

/// Does this session carry a (non-empty) delegated-from marker?
pub fn is_delegated(s: &Session) -> bool {
    s.delegated_from
        .as_deref()
        .is_some_and(|d| !d.trim().is_empty())
}

/// Does `parent` answer to the `from` marker a child carries? The marker is the parent's tmux
/// session when it had one, else its headline (what `delegate` stamps).
fn answers_to(parent: &Session, from: &str) -> bool {
    parent.session_id.as_deref() == Some(from)
        || parent.tmux_session.as_deref() == Some(from)
        || parent.headline() == from
}

/// The parent row of a delegated child among `rows`, if that parent is still running.
pub fn parent_of<'a>(child: &Session, rows: &'a [Session]) -> Option<&'a Session> {
    let from = child.delegated_from.as_deref()?.trim();
    if from.is_empty() {
        return None;
    }
    let ck = child.row_key();
    rows.iter()
        .find(|p| p.row_key() != ck && answers_to(p, from))
}

/// The sessions delegated from `parent`, in `rows` order.
pub fn children_of<'a>(parent: &Session, rows: &'a [Session]) -> Vec<&'a Session> {
    let pk = parent.row_key();
    rows.iter()
        .filter(|c| {
            c.row_key() != pk
                && is_delegated(c)
                && parent_of(c, rows).is_some_and(|p| p.row_key() == pk)
        })
        .collect()
}

/// Split `rows` into (top-level, orphans). Top-level keeps `rows` order and drops any delegated
/// child whose parent is present; orphans are delegated children with no living parent.
pub fn partition(rows: &[Session]) -> (Vec<&Session>, Vec<&Session>) {
    let mut top = Vec::new();
    let mut orphans = Vec::new();
    for s in rows {
        if is_delegated(s) {
            if parent_of(s, rows).is_some() {
                continue;
            }
            orphans.push(s);
        } else {
            top.push(s);
        }
    }
    (top, orphans)
}

/// The rows a list shows at top level: non-delegated in order, then orphan delegates at the end.
/// This is what the Sessions list (and its cursor) walk; children are reached through the parent.
pub fn visible(rows: &[Session]) -> Vec<Session> {
    let (top, orphans) = partition(rows);
    top.into_iter().chain(orphans).cloned().collect()
}

/// The Sessions tab always groups helpers; a hidden operator or closed parent
/// does not turn its helpers into independent work sessions.
pub fn dashboard_rows(rows: &[Session]) -> Vec<Session> {
    rows.iter().filter(|s| !is_delegated(s)).cloned().collect()
}

/// A parent's delegated children, summed up for the "⤷ N" badge.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Fanout {
    pub count: usize,
    pub waiting: usize,
    pub busy: usize,
    pub idle: usize,
}

impl Fanout {
    /// The one status the badge takes on: the most urgent a child is in.
    pub fn status(&self) -> &'static str {
        if self.waiting > 0 {
            "waiting"
        } else if self.busy > 0 {
            "busy"
        } else {
            "idle"
        }
    }
}

/// Count a parent's children by status (for its badge). Empty when the parent delegated nothing.
pub fn fanout(parent: &Session, rows: &[Session]) -> Fanout {
    let mut f = Fanout::default();
    for c in children_of(parent, rows) {
        f.count += 1;
        match c.status.as_str() {
            "waiting" => f.waiting += 1,
            "busy" => f.busy += 1,
            _ => f.idle += 1,
        }
    }
    f
}

// --- Auto-close: a finished delegated session saves its answer and closes itself ---------------
//
// When a delegated (or Claw-spawned) session finishes its task, the dashboard's supervision pass
// captures its final answer — so `bearclaw delegate result <handle>` keeps working after the
// session is gone — and kills its tmux session (which ends the agent). It is left alone when it is
// waiting on input/approval, when the user has opened or attached to it, or when it was started
// with `--keep` (an `@bearclaw_keep` tmux option).

/// A delegated session's final answer from its transcript (Claude from `~/.claude`, Codex / pi from
/// the transcript discovery found): the same text `delegate --wait` prints and a job captures.
pub fn session_answer(s: &Session) -> Option<String> {
    use crate::core::harness::Harness;
    match s.harness {
        Harness::Claude => {
            let sid = s.session_id.as_deref()?;
            let path = crate::core::context::locate_transcript(
                &crate::core::discovery::claude_home(),
                s.cwd.as_deref(),
                sid,
            )?;
            crate::core::context::last_assistant_text(&path)
        }
        h => crate::core::harness::last_answer(h, Path::new(s.transcript.as_deref()?)),
    }
}

/// Where a closed delegated session's final answer is kept so `delegate result <handle>` still
/// works after the session is gone: `$BEARCLAW_DELEGATE_RESULTS_DIR`, else
/// `${XDG_STATE_HOME:-~/.local/state}/bearclaw/delegate-results`.
pub fn results_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("BEARCLAW_DELEGATE_RESULTS_DIR").filter(|p| !p.is_empty()) {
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
        .join("bearclaw/delegate-results")
}

/// The file a handle's saved answer lives in. The handle (a tmux session name) is reduced to a safe
/// basename so both save and load resolve to the same path.
fn result_file(handle: &str) -> PathBuf {
    let safe: String = handle
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    results_dir().join(format!("{safe}.txt"))
}

/// Persist a delegated session's final answer under its handle (best effort).
pub fn save_result(handle: &str, answer: &str) {
    let path = result_file(handle);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, answer);
}

/// A previously saved final answer for `handle` (an auto-closed session's), if one was kept.
pub fn load_result(handle: &str) -> Option<String> {
    std::fs::read_to_string(result_file(handle))
        .ok()
        .filter(|s| !s.is_empty())
}

/// Read a session-level tmux option (`@name`) off `tmux_session`; None when unset or tmux errs.
fn tmux_opt(tmux_session: &str, name: &str) -> Option<String> {
    let out = crate::core::tools::tmux_cmd()
        .args(["show-options", "-t", tmux_session, "-qv", name])
        .output()
        .ok()?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// Is a tmux client currently attached to `tmux_session`? (The user is looking at it.)
fn is_attached(tmux_session: &str) -> bool {
    crate::core::tools::tmux_cmd()
        .args([
            "display-message",
            "-p",
            "-t",
            tmux_session,
            "#{session_attached}",
        ])
        .output()
        .ok()
        .map(|o| {
            let n = String::from_utf8_lossy(&o.stdout).trim().to_string();
            !n.is_empty() && n != "0"
        })
        .unwrap_or(false)
}

/// Set a session-level tmux flag (best effort).
fn set_flag(tmux_session: &str, name: &str, value: &str) {
    let _ = crate::core::tools::tmux_cmd()
        .args(["set-option", "-t", tmux_session, name, value])
        .status();
}

/// Flag a session as kept — never auto-closed (the `--keep` flag on `spawn` / `delegate`).
pub fn mark_keep(tmux_session: &str) {
    set_flag(tmux_session, "@bearclaw_keep", "1");
}

/// Flag a session as touched by the user (opened or attached), so it is never auto-closed.
pub fn mark_touched(tmux_session: &str) {
    set_flag(tmux_session, "@bearclaw_touched", "1");
}

/// May a *finished* delegated session be auto-closed now? It must not be flagged keep, must not
/// have been opened/typed into by the user, and must not have a client attached right now. (The
/// caller owns the rest: delegated, just went idle, and not waiting on input.)
pub fn may_autoclose(s: &Session) -> bool {
    let Some(ts) = s.tmux_session.as_deref().filter(|t| !t.is_empty()) else {
        return false;
    };
    tmux_opt(ts, "@bearclaw_keep").is_none()
        && tmux_opt(ts, "@bearclaw_touched").is_none()
        && !is_attached(ts)
}

/// Save a finished delegated session's final answer (so `delegate result` still works) and close it
/// — tmux kill-session ends the agent process. Returns the saved answer, or None when none was
/// captured yet, in which case nothing is closed so the answer is never lost.
pub fn capture_and_close(s: &Session) -> Option<String> {
    let ts = s.tmux_session.as_deref().filter(|t| !t.is_empty())?;
    let answer = session_answer(s)?;
    save_result(ts, &answer);
    let _ = crate::core::tmux::kill_session(ts);
    Some(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::discovery::Backend;

    /// A session with just enough set to drive the matching.
    fn sess(name: &str, tmux: Option<&str>, status: &str, from: Option<&str>) -> Session {
        Session {
            pid: name.bytes().map(i64::from).sum(), // a stable, distinct pid per name
            session_id: Some(name.to_string()),
            name: Some(name.to_string()),
            status: status.to_string(),
            backend: Backend::Tmux,
            tmux_session: tmux.map(str::to_string),
            delegated_from: from.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn a_child_groups_under_the_parent_whose_tmux_session_it_names() {
        let rows = vec![
            sess("parent", Some("work-main"), "idle", None),
            sess("kid-a", Some("deleg-1"), "busy", Some("work-main")),
            sess("kid-b", Some("deleg-2"), "waiting", Some("work-main")),
            sess("other", Some("other-main"), "idle", None),
        ];
        let (top, orphans) = partition(&rows);
        let names = |v: &[&Session]| {
            v.iter()
                .map(|s| s.name.clone().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&top), vec!["parent", "other"]);
        assert!(orphans.is_empty());

        let parent = &rows[0];
        let kids = children_of(parent, &rows);
        assert_eq!(names(&kids), vec!["kid-a", "kid-b"]);

        let f = fanout(parent, &rows);
        assert_eq!((f.count, f.busy, f.waiting), (2, 1, 1));
        // A waiting child wins the badge.
        assert_eq!(f.status(), "waiting");

        // The other session delegated nothing.
        assert_eq!(fanout(&rows[3], &rows).count, 0);
    }

    #[test]
    fn an_orphan_child_stays_visible_at_the_bottom() {
        let rows = vec![
            sess("alive", Some("alive-main"), "idle", None),
            sess("lost-kid", Some("deleg-9"), "busy", Some("gone-main")),
        ];
        let (top, orphans) = partition(&rows);
        assert_eq!(top.len(), 1);
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].name.as_deref(), Some("lost-kid"));
        assert_eq!(dashboard_rows(&rows).len(), 1);
        // The CLI filtered listing keeps top-level first, then the orphan.
        let v = visible(&rows);
        assert_eq!(
            v.iter()
                .map(|s| s.name.clone().unwrap())
                .collect::<Vec<_>>(),
            vec!["alive", "lost-kid"]
        );
        // With no living parent it reads as its own session, not a child of anyone.
        assert!(parent_of(&rows[1], &rows).is_none());
    }

    #[test]
    fn a_parent_without_a_tmux_session_is_matched_by_its_headline() {
        let mut parent = sess("ui-fix", None, "busy", None);
        parent.gen_title = Some("Rework the picker".into());
        let from = parent.headline();
        let child = sess("kid", Some("deleg-5"), "idle", Some(&from));
        let rows = vec![parent, child];
        assert_eq!(
            parent_of(&rows[1], &rows).and_then(|p| p.name.clone()),
            Some("ui-fix".into())
        );
    }

    #[test]
    fn a_plain_session_is_not_delegated() {
        assert!(!is_delegated(&sess("x", Some("x"), "idle", None)));
        assert!(!is_delegated(&sess("x", Some("x"), "idle", Some("  "))));
        assert!(is_delegated(&sess("x", Some("x"), "idle", Some("parent"))));
    }

    // A closed delegated session's answer survives in the results store, so `delegate result`
    // still prints it after the session (and its transcript access) is gone.
    #[test]
    fn a_saved_answer_round_trips_by_handle() {
        let _guard = crate::core::config::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: the lock serialises every test that points an env var at a fixture.
        unsafe { std::env::set_var("BEARCLAW_DELEGATE_RESULTS_DIR", dir.path()) };

        assert!(load_result("deleg-120000").is_none());
        save_result("deleg-120000", "the final answer");
        assert_eq!(
            load_result("deleg-120000").as_deref(),
            Some("the final answer")
        );
        // An empty saved answer reads as "nothing captured", not an empty string.
        save_result("deleg-120000", "");
        assert!(load_result("deleg-120000").is_none());

        unsafe { std::env::remove_var("BEARCLAW_DELEGATE_RESULTS_DIR") };
    }
}
