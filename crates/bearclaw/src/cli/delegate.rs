//! `bearclaw delegate`: hand a task to another agent in a new, visible session.
//!
//! A session can delegate work to a different harness or model — "give this to Codex", "let Claude
//! Opus do this" — and get the result back. The delegated session is an ordinary tmux session: it
//! shows up in `bearclaw list` / the web, marked as delegated from the session that started it (the
//! `@bearclaw_delegated_from` tmux option, surfaced as [`Session::delegated_from`]). It runs the
//! agent autonomously (the same no-prompt flag analyses use) so the work completes without the
//! delegator babysitting approval prompts.
//!
//! With `--wait`, the command blocks until the delegated session finishes its turn and prints its
//! final answer (the last assistant message of the transcript, the way `jobs` captures a report).
//! Without it, the command prints the session handle and returns; `bearclaw delegate result <handle>`
//! fetches the answer later (a delegated session stays idle in the list after it finishes).

use std::path::Path;
use std::time::{Duration, Instant};

use crate::cli::commands::{clean_model, with_model};
use crate::core::discovery::{self, Backend, Session};
use crate::core::harness::Harness;
use crate::core::{backend, tools};
use crate::error::{Error, Result};

/// `bearclaw delegate …`.
#[derive(clap::Subcommand)]
pub enum DelegateAction {
    /// Print a delegated session's latest answer (its last assistant message)
    Result {
        /// The session handle `delegate` printed (its tmux session / name)
        handle: String,
    },
}

/// How long `--wait` polls before giving up, in seconds.
const DEFAULT_WAIT_SECS: u64 = 1800;

/// Append `flag` to `base` unless it is already there (a configured launcher may include it).
fn ensure_flag(base: String, flag: &str) -> String {
    if base.split_whitespace().any(|w| w == flag) {
        base
    } else {
        format!("{base} {flag}")
    }
}

/// The autonomous launcher for a delegated session: the resolved harness command plus the flag
/// that keeps it from stopping on a permission/approval prompt (so `--wait` can actually finish).
/// Claude also drops a shell-wide `ANTHROPIC_MODEL` pin, as every bearclaw-started Claude does.
fn autonomous_launcher(h: Harness) -> String {
    match h {
        Harness::Claude => {
            tools::without_model_env(&ensure_flag(h.command(), "--dangerously-skip-permissions"))
        }
        Harness::Codex => ensure_flag(h.command(), "--dangerously-bypass-approvals-and-sandbox"),
        Harness::Pi => h.command(),
    }
}

/// A default handle for a delegated session when `--name` was not given: `deleg-HHMMSS`.
fn default_name() -> String {
    format!("deleg-{}", chrono::Local::now().format("%H%M%S"))
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    prompt: Option<String>,
    harness: Option<String>,
    model: Option<String>,
    dir: Option<String>,
    name: Option<String>,
    wait: bool,
    keep: bool,
    timeout: Option<u64>,
    action: Option<DelegateAction>,
) -> Result<()> {
    if let Some(DelegateAction::Result { handle }) = action {
        return print_result(&handle);
    }
    let task = prompt.unwrap_or_default();
    if task.trim().is_empty() {
        return Err(Error::Other(
            "a task is required — bearclaw delegate --harness <h> \"<task>\"".into(),
        ));
    }
    let harness = match harness.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
        Some(h) => {
            Harness::parse(h).ok_or_else(|| Error::Other(format!("unknown harness `{h}`")))?
        }
        None => Harness::Claude,
    };
    let model = model.as_deref().map(clean_model).transpose()?.flatten();
    let dir = dir.as_deref().map(tools::expand_tilde).unwrap_or_else(|| {
        std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| ".".into())
    });
    if !Path::new(&dir).is_dir() {
        return Err(Error::Other(format!("no such directory: {dir}")));
    }

    let launcher = with_model(&autonomous_launcher(harness), model.as_deref());
    // The session that is delegating (the one this command was launched from), for the marker.
    let parent = delegating_parent();
    let name = name
        .map(|n| crate::core::tmux::sanitize_name(&n))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(default_name);
    // A unique tmux session so the handle never collides with an existing one.
    let tmux_session = backend::unique_tmux_name(&name, &backend::tmux_session_names());

    if crate::core::hosts::dry_run() {
        let line = backend::launch_command(
            &dir,
            backend::Prompt::Inline(&task),
            Some(&name),
            &launcher,
            harness,
        );
        println!("dry-run: would delegate to a {harness} session: {line}");
        return Ok(());
    }

    let (_, tmux) = backend::spawn_tagged(
        Backend::Tmux,
        &dir,
        backend::Prompt::Inline(&task),
        Some(&name),
        Some(&tmux_session),
        false,
        &launcher,
        harness,
        None,
        parent.as_deref(),
    )
    .map_err(|e| Error::Other(e.to_string()))?;
    let handle = tmux.unwrap_or(tmux_session);

    // `--keep` opts the session out of auto-close: it stays open after it finishes, for a session
    // the user means to keep working in.
    if keep {
        crate::core::delegation::mark_keep(&handle);
    }

    if wait {
        let answer = wait_for_answer(&handle, harness, timeout.unwrap_or(DEFAULT_WAIT_SECS))?;
        println!("{answer}");
    } else {
        let whom = match &model {
            Some(m) => format!("{harness} ({m})"),
            None => harness.to_string(),
        };
        println!(
            "delegated to {whom} in session {handle}\nfetch the answer with: bearclaw delegate result {handle}"
        );
    }
    Ok(())
}

/// The session this `delegate` was launched from. First the process tree ([`discovery::origin`]),
/// which works for a Claude session running the command directly; then, as a fallback, the tmux
/// pane in `$TMUX_PANE` — Codex runs a command in its own pane but behind a sandbox wrapper the
/// pid walk cannot see through, yet the pane id still rides in the environment.
pub(crate) fn delegating_parent() -> Option<String> {
    let source = std::env::var("BEARCLAW_SHARED_PARENT").ok().filter(|id| {
        !id.is_empty()
            && id.len() <= 128
            && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    });
    if let Some(id) = source {
        return Some(id);
    }
    if let Some(s) = discovery::origin() {
        return Some(delegator_label(&s));
    }
    if let Some(pane) = std::env::var("TMUX_PANE").ok().filter(|s| {
        s.strip_prefix('%')
            .is_some_and(|n| n.parse::<u64>().is_ok())
    }) {
        if let Some(row) = discovery::discover()
            .into_iter()
            .find(|s| s.handle.as_deref() == Some(&pane))
        {
            return Some(delegator_label(&row));
        }
        let target = crate::core::tools::tmux_cmd()
            .args([
                "display-message",
                "-p",
                "-t",
                &pane,
                "#{pane_id} #{session_name}",
            ])
            .output()
            .ok()?;
        let text = std::str::from_utf8(&target.stdout).ok()?.trim();
        if let Some((found, session)) = text.split_once(' ')
            && found == pane
            && target.status.success()
        {
            return shared_parent(session);
        }
    }
    // Local shell sandboxes can filter both environment variables. A headless
    // provider still descends from the shared editor's tmux pane process.
    let procs = crate::core::procs::table();
    let ancestors = crate::core::procs::ancestors(&procs, std::process::id().into(), 32);
    let output = crate::core::tools::tmux_cmd()
        .args(["list-panes", "-a", "-F", "#{pane_pid} #{session_name}"])
        .output()
        .ok()?;
    let panes = String::from_utf8_lossy(&output.stdout);
    ancestors.iter().find_map(|pid| {
        panes.lines().find_map(|line| {
            let (p, name) = line.split_once(' ')?;
            (p.parse::<i64>().ok() == Some(*pid))
                .then(|| shared_parent(name))
                .flatten()
        })
    })
}

fn shared_parent(session: &str) -> Option<String> {
    if session == crate::core::claw::SHARED_SESSION {
        return Some(crate::core::claw::SESSION.into());
    }
    session
        .strip_prefix("bc-chat-")
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

fn delegator_label(s: &Session) -> String {
    s.tmux_session
        .clone()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| s.headline())
}

/// Poll the delegated session until it has finished its turn, then return its final answer.
fn wait_for_answer(handle: &str, harness: Harness, timeout_secs: u64) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        if let Some(s) = find_session(handle) {
            // Finished its turn (not still working) and has produced an answer.
            if s.status != "busy"
                && let Some(answer) = crate::core::delegation::session_answer(&s)
            {
                return Ok(answer);
            }
            // Blocked on a human despite the autonomous launcher — report it rather than hang.
            if s.status == "waiting" {
                return Err(Error::Other(format!(
                    "delegated session {handle} is waiting for input ({}) — open it to unblock",
                    s.waiting_for.as_deref().unwrap_or("approval")
                )));
            }
        }
        if Instant::now() >= deadline {
            return Err(Error::Other(format!(
                "timed out after {timeout_secs}s waiting for {harness} session {handle}; its answer is still fetchable with: bearclaw delegate result {handle}"
            )));
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// Print a delegated session's current answer (for `delegate result <handle>`). A live session is
/// read from its transcript; a session that auto-closed when it finished is read from the saved
/// answer the close kept under its handle.
fn print_result(handle: &str) -> Result<()> {
    if let Ok(s) = discovery::resolve(handle)
        && let Some(a) = crate::core::delegation::session_answer(&s)
    {
        println!("{a}");
        return Ok(());
    }
    if let Some(a) = crate::core::delegation::load_result(handle) {
        println!("{a}");
        return Ok(());
    }
    Err(Error::Other(format!(
        "no answer captured for {handle} — it has not finished a turn, or was closed before it answered"
    )))
}

/// The session whose tmux session is exactly `handle` (the stable delegation handle).
fn find_session(handle: &str) -> Option<Session> {
    discovery::discover()
        .into_iter()
        .find(|s| s.tmux_session.as_deref() == Some(handle))
}
