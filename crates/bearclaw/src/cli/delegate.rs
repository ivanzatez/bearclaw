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
use crate::core::{backend, context, tools};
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
    let parent = delegating_session();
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
    )
    .map_err(|e| Error::Other(e.to_string()))?;
    let handle = tmux.unwrap_or(tmux_session);

    // Mark the session as delegated from its parent (surfaced in list / web as "⇐ from X").
    if let Some(p) = &parent {
        mark_delegated_from(&handle, &delegator_label(p));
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
pub(crate) fn delegating_session() -> Option<Session> {
    if let Some(s) = discovery::origin() {
        return Some(s);
    }
    let pane = std::env::var("TMUX_PANE").ok().filter(|p| !p.is_empty())?;
    discovery::discover()
        .into_iter()
        .find(|s| s.handle.as_deref() == Some(pane.as_str()))
}

/// A short identifier for the delegating session, for the marker.
pub(crate) fn delegator_label(s: &Session) -> String {
    s.tmux_session
        .clone()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| s.headline())
}

/// Set the `@bearclaw_delegated_from` tmux option on the delegated session (best effort).
pub(crate) fn mark_delegated_from(tmux_session: &str, from: &str) {
    let _ = crate::core::tools::tmux_cmd()
        .args([
            "set-option",
            "-t",
            tmux_session,
            "@bearclaw_delegated_from",
            from,
        ])
        .status();
}

/// Poll the delegated session until it has finished its turn, then return its final answer.
fn wait_for_answer(handle: &str, harness: Harness, timeout_secs: u64) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        if let Some(s) = find_session(handle) {
            // Finished its turn (not still working) and has produced an answer.
            if s.status != "busy"
                && let Some(answer) = session_answer(&s)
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

/// Print a delegated session's current answer (for `delegate result <handle>`).
fn print_result(handle: &str) -> Result<()> {
    let s = discovery::resolve(handle).map_err(Error::Other)?;
    match session_answer(&s) {
        Some(a) => {
            println!("{a}");
            Ok(())
        }
        None => Err(Error::Other(format!(
            "no answer captured yet for {} — it has not finished a turn",
            s.headline()
        ))),
    }
}

/// The session whose tmux session is exactly `handle` (the stable delegation handle).
fn find_session(handle: &str) -> Option<Session> {
    discovery::discover()
        .into_iter()
        .find(|s| s.tmux_session.as_deref() == Some(handle))
}

/// A session's final answer from its transcript: Claude from `~/.claude`, Codex / pi from the
/// transcript path discovery already found.
fn session_answer(s: &Session) -> Option<String> {
    match s.harness {
        Harness::Claude => {
            let sid = s.session_id.as_deref()?;
            let path =
                context::locate_transcript(&discovery::claude_home(), s.cwd.as_deref(), sid)?;
            context::last_assistant_text(&path)
        }
        h => crate::core::harness::last_answer(h, Path::new(s.transcript.as_deref()?)),
    }
}
