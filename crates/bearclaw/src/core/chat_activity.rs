//! Overlay shared-chat work on the original row for display. Supervision and
//! restore still use the native session's state and process identity.
use crate::core::{discovery, procs, tools};
use std::collections::{HashMap, HashSet};
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

pub fn chat_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| tools::home_dir().unwrap_or_default().join(".local/state"))
        .join("bearclaw/chats")
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

fn active_turn(path: &Path) -> bool {
    File::open(path).is_ok_and(|f| matches!(f.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

// Older chat frontends have no activity lock. Their terminal starts one Python
// UI, whose only child is the per-turn launcher (including configured wrappers).
fn active_panes(panes: &str, processes: &[procs::Proc]) -> HashMap<String, bool> {
    let roots: HashMap<i64, &str> = panes
        .lines()
        .filter_map(|line| {
            let (name, pid) = line.split_once('\t')?;
            Some((pid.parse().ok()?, name.strip_prefix("bc-chat-")?))
        })
        .collect();
    let parents: HashSet<_> = processes.iter().map(|p| p.ppid).collect();
    processes
        .iter()
        .filter(|p| {
            Path::new(&p.name)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().starts_with("python"))
        })
        .filter_map(|p| {
            roots
                .get(&p.ppid)
                .map(|id| (id.to_string(), parents.contains(&p.pid)))
        })
        .collect()
}

pub fn stamp(rows: &mut [discovery::Session]) {
    if !cfg!(unix) || discovery::is_fixture() {
        return;
    }
    let panes = tools::tmux_cmd()
        .args(["list-panes", "-a", "-F", "#{session_name}\t#{pane_pid}"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    let active = if panes.lines().any(|l| l.starts_with("bc-chat-")) {
        active_panes(&panes, &procs::table())
    } else {
        HashMap::new()
    };
    let dir = chat_dir().join("activity");
    for row in rows {
        if row.waiting_for.is_none()
            && row.status != "waiting"
            && let Some(id) = row.session_id.as_deref()
            && safe_id(id)
        {
            if active.get(id) == Some(&true) || active_turn(&dir.join(id)) {
                row.status = "busy".into();
            } else if active.contains_key(id) && row.status == "shell" {
                row.status = "idle".into();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_running_chat_turn_marks_its_source() {
        let proc = |pid, ppid, name: &str| procs::Proc {
            pid,
            ppid,
            name: name.into(),
        };
        let ps = [
            proc(31, 30, "/bin/Python"),
            proc(41, 40, "python3"),
            proc(32, 31, "codex"),
            proc(51, 50, "python3"),
            proc(52, 51, "claude"),
        ];
        let result = active_panes("bc-chat-active\t30\nbc-chat-idle\t40\nother\t50", &ps);
        assert_eq!(
            result,
            HashMap::from([("active".to_owned(), true), ("idle".to_owned(), false)])
        );
    }
    #[test]
    fn an_unlocked_or_abandoned_marker_is_idle() {
        let file = tempfile::NamedTempFile::new().unwrap();
        assert!(!active_turn(file.path()));
        file.as_file().lock().unwrap();
        assert!(active_turn(file.path()));
        file.as_file().unlock().unwrap();
        assert!(!active_turn(file.path()));
    }
}
