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

/// Does this session carry a (non-empty) delegated-from marker?
pub fn is_delegated(s: &Session) -> bool {
    s.delegated_from
        .as_deref()
        .is_some_and(|d| !d.trim().is_empty())
}

/// Does `parent` answer to the `from` marker a child carries? The marker is the parent's tmux
/// session when it had one, else its headline (what `delegate` stamps).
fn answers_to(parent: &Session, from: &str) -> bool {
    parent.tmux_session.as_deref() == Some(from) || parent.headline() == from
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
        // `visible` keeps top-level first, then the orphan.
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
}
