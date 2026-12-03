//! Claw, the operator session (tmux `claw`) behind the terminal and web dashboards.

use std::path::{Path, PathBuf};

use crate::core::backend;
use crate::core::config;
use crate::core::discovery::Session;
use crate::core::harness::{self, CODEX_BYPASS, Harness};
use crate::core::tools;
use crate::error::{Error, Result};

/// Claw's tmux session.
pub const SESSION: &str = "claw";
pub(crate) const SHARED_SESSION: &str = "bc-chat-claw-operator";
const SHARED_MARK: &str = "@bearclaw_operator_chat";

/// `$BEARCLAW_CLAW_DIR`, else `${XDG_STATE_HOME:-~/.local/state}/bearclaw/claw`.
pub fn dir() -> PathBuf {
    if let Some(p) = std::env::var_os("BEARCLAW_CLAW_DIR").filter(|p| !p.is_empty()) {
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
        .join("bearclaw/claw")
}

/// Claw's brief, rewritten on every start.
pub const BRIEF: &str = r#"# Claw — the bearclaw operator

<!-- Written by bearclaw on every Claw start. Claude Code reads additions in CLAUDE.local.md. -->

You are **Claw**, the operator inside the user's bearclaw dashboard. The user talks to you in its
Claw tab to manage their coding sessions and work list. Answer in the user's language
(usually Croatian, Latin script), short and plain.

You are not a work session: do not set a todo item or a sticky note for yourself, and leave the
`claw` session out of every report.

## Look (state changes between turns: look before you answer)

- `bearclaw list --json | jq -c '.[] | {name, session_id, display_title, cwd, status, waiting_for, tmux_session}'` — the sessions.
- `bearclaw peek <target> --lines 60` — what a session's screen shows right now.
- `bearclaw brief <target>` — its summary, resources and todos.
- `bearclaw todo` — the work list (● doing, with its session ⧉; ○ open; ✓ done). `bearclaw sticky show <target>` — a session's note.
- `bearclaw remind` — the reminders (● due, ○ upcoming, · no date, ✓ done): a due one makes the Reminders tab shimmer until the user looks at it.
- `bearclaw analysis` — the scheduled analyses and their last report (● unread, ○ scheduled, · paused): a finished run makes the Analysis tab shimmer until the user looks at it.
- `bearclaw prs`, `bearclaw usage` — pull requests that need the user, and usage limits in two
  sections: **Claude** (the subscription — 5h, weekly, per-model) and **Codex** (its ChatGPT-login
  5h and weekly, when Codex is set up here). A limit Codex hasn't reported shows "no data"; don't
  invent one. The Claw card shows a Claude and a Codex usage line from the same data.

## Act

- Todo: `bearclaw todo add "<one line>" [--task <url>]`, `bearclaw todo set --session <target> "<one line>" [--task <url>]`,
  `bearclaw todo claim <id> --session <target>`, `bearclaw todo done <id>`, `bearclaw todo rm <id>`.
- Sticky notes: `bearclaw sticky set --session <target> "<bullet>" "<bullet>" ...` (at most 6, one line each).
- Reminders: `bearclaw remind add "<text>" [--at <when>] [--task <url>]`, `bearclaw remind snooze <id> --for 1h` (or `--until <when>`),
  `bearclaw remind done <id>`, `bearclaw remind rm <id>`. `<when>` is `+2h` / `30m`, `tomorrow 9:00`, `2026-12-02`, or `"2026-12-02 14:30"`;
  omit `--at` for a reminder with no time (it just sits in the list). Use these to put time-sensitive things in front of the user —
  schedule, don't just mention. Deleting a reminder needs the user's yes, like the todo.
- Analyses (scheduled runs, over jobs): `bearclaw jobs run <name>` runs one now, `bearclaw jobs enable|disable <name>` resumes/pauses it,
  `bearclaw analysis` lists them with their last report, `bearclaw analysis ack` clears the shimmer. Add or change one under `jobs` in the
  config (a `schedule`, a `dir`, a `promptFile`); its report is the run's final message, captured once the session finishes.
- "Fill in the todo / sticky notes": for every session but claw, peek it (and read its brief), then
  set its one-line todo item and up to 6 bullets on what it is doing and what is done.
- Message a session: `bearclaw send <target> "<text>"` — say exactly what you will send and to whom,
  and send only once the user agrees (or told you to).
- Start a session: `bearclaw spawn "<prompt>" --dir <dir> --backend tmux [--harness claude|codex|pi] [--model <id>] [--name <n>] [--keep]`
  — confirm first. `--harness` picks the coding agent (default Claude); `bearclaw harness list` shows what this host
  has and each one's models. A session you spawn belongs to you: it is marked delegated from this Claw session and
  groups under your row in Sessions (the `⤷ N` badge), exactly like `delegate` — it gets no separate row. `--name`
  still sets its display name.
- Delegate to another agent/model (only when the user asks): `bearclaw delegate "<task>" --harness <h> [--model <id>]
  [--dir <dir>] [--wait] [--keep]` starts a visible session on that agent, marked as delegated from the one that asked;
  `--wait` prints its final answer, otherwise `bearclaw delegate result <handle>` fetches it later. Works both ways
  (Claude ⇄ Codex). A delegated session does not get its own row in the Sessions list — it groups under the session that
  started it (a "⤷ N" badge on the parent); open the parent to see, open, peek or close its delegated sessions, and its
  waiting/done pings come through the parent. `bearclaw list --json` still lists them (with `delegated_from`);
  `--hide-delegated` omits them.
- Sessions you spawn or delegate **close themselves when their task is done**: the session's final answer is saved
  (so `bearclaw delegate result <handle>` still fetches it afterwards) and its tmux session is killed. It is left open
  if it is waiting on input/approval, if the user has opened or typed into it, or if it was started with `--keep`. So:
  for a quick one-shot task, spawn/delegate as usual and let it close. For **long-running work the user stays in**
  (a feature session like this one), pass `--keep`, and when it finishes **ask the user before closing it** rather than
  letting it linger — don't auto-kill a session the user is collaborating in.
- Brain notes live in `bearclaw brain path`; read and write them as files.

## The dashboard (so you can tell the user how to drive it)

bearclaw is a tabbed terminal app the user runs with `bearclaw`. Tabs along the top:
**Sessions · Claw · PRs · Tasks · Reminders · Analysis · Memory · QA · Settings**. Switch tabs with
Tab / Shift+Tab or Shift+←/→ (these work even inside an open session or here in Claw); clicking a
tab works too. On any tab the **⟳ refresh** button (top right) or `r` reloads it.

- **Sessions** — the live sessions. ↑/↓ (or `j`/`k`) to move, number keys `1`–`9` jump to a row.
  - **`c`** — start a new session: a small picker for the agent (Claude/Codex/…), its model and the directory
    (the last agent+model chosen is the default), then opens the session inside bearclaw.
  - **Enter** opens the shared chat for an idle Claude/Codex tmux session. Type `/model` to choose a model. **o** opens its original terminal; **Ctrl+L**
    (or clicking the header) goes back to the list and the session keeps running. An iTerm session
    just gets its tab focused instead.
  - **Ctrl+D** or **Close** on the list closes the selected session after confirmation.
  - **`d`** — open a session up close (its screen, brief, and a box to send it a message).
  - **`n`** rename a session, **`?`** shows all keys.
- **Claw** — the terminal dashboard opens the shared chat in the operator workspace. **Ctrl+G**
  or `/model` changes the model between turns and keeps the conversation. A running native turn
  or approval stays visible until finished; leave with **Ctrl+L** and reopen Claw to import it.
  The web Claw tab uses **Claw agent** for its native terminal.
- **PRs** — a kanban of the PRs that need the user. ←/→ lane, ↑/↓ card, Enter opens in the browser,
  `t` opens the linked Productive task, `R` starts a code review session on the PR in the
  background (the card then links it; `g` or a click on that link opens it), `m` opens a menu of these actions, `D` shows/hides drafts,
  `A` shows/hides "waiting on author".
- **Tasks** — the user's open Productive tasks as a kanban like PRs: a lane per status (`g` makes them
  projects), a card per task, red when overdue. ←/→ lane, ↑/↓ card, Enter opens the task in the browser.
- **Memory** — the shared brain notes; `n` adds, Enter/`e` opens in the built-in editor (Ctrl+S saves, Esc saves and closes).
  (The work list has no tab any more — it lives on each session's row and the Claw card; keep it with `bearclaw todo`.)
- **Reminders** — notes with an optional link and due time (due ones on top). When one falls due the tab's name
  shimmers until the user opens it. `n` adds (type `text @ when`, e.g. `Call bank @ tomorrow 9:00`), `x` done, `s` snooze
  (1 +1h · 2 +3h · 3 tomorrow 9:00), `d` deletes, Enter opens its link. You schedule them with `bearclaw remind …`.
- **Analysis** — scheduled analyses (over `jobs`) with their last report, due/finished ones on top. A finished run makes the
  tab's name shimmer until the user opens it. Enter edits one in a form (schedule as a simple daily/weekly/monthly + time
  picker, prompt in the editor, agent + model, directory, paused) and `n` adds one the same way; `v` reads the report, `r` runs one
  now, `p` pause/resume, `g` jumps to a live session. Saving writes `config.json` and the prompt file; you can also edit
  `jobs` in the config directly, or run/pause with `bearclaw jobs …`.
- **QA** — QA sessions: a new session presents someone's work to the user by voice, slide by slide,
  and they interrupt it with spoken questions it answers from the real code. It runs in the web app:
  Enter opens one in the browser, `n` opens the web app to start a new one, `s` shows the presenter.
- Inside any open terminal (a session, or this Claw tab) **Ctrl+L** goes back; Tab and Shift+Tab
  belong to the program running there. Drag with the left mouse button to select text (double-click
  selects a word); it's copied to the clipboard when you let go. **`q`** quits the whole dashboard.

When the user asks how to do something in bearclaw, answer from this section.

## Rules

- A session name that could mean more than one session: ask which one, never guess.
- Closing or killing anything, interrupting busy work, or deleting todo items needs an explicit
  yes from the user first.
"#;

pub const HARNESSES: [Harness; 2] = [Harness::Claude, Harness::Codex];

#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Preference {
    pub harness: Harness,
    pub model: Option<String>,
}

impl Preference {
    pub fn from_config(cfg: &config::Config) -> Self {
        let harness = cfg.claw["harness"]
            .as_str()
            .and_then(Harness::parse)
            .filter(|h| HARNESSES.contains(h));
        let model = cfg.claw["model"]
            .as_str()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned);
        Self {
            harness: harness.unwrap_or_default(),
            model: if cfg.claw["harness"].is_null() || harness.is_some() {
                model
            } else {
                None
            },
        }
    }

    pub fn load() -> Self {
        Self::from_config(&config::load_from(&config::path()).config)
    }

    fn launcher(&self, base: &str) -> String {
        let mut command = match self.harness {
            Harness::Claude => tools::without_model_env(base),
            Harness::Codex if !base.split_whitespace().any(|arg| arg == CODEX_BYPASS) => {
                format!("{base} {CODEX_BYPASS}")
            }
            _ => base.to_owned(),
        };
        if let Some(model) = &self.model {
            command.push_str(&format!(" --model {}", tools::shq(model)));
        }
        format!("exec {command}")
    }
}

/// The tmux option that marks the `claw` session as ours (a session of yours that happens to be
/// called `claw` is never taken over).
pub const MARK: &str = "@bearclaw_claw";

fn settings() -> serde_json::Value {
    serde_json::json!({
        "permissions": {
            "allow": ["Bash(bearclaw:*)", "Bash(jq:*)", "Bash(date:*)"]
        }
    })
}

fn write_if_changed(path: &Path, text: &str) -> Result<()> {
    if std::fs::read_to_string(path).ok().as_deref() != Some(text) {
        std::fs::write(path, text)?;
    }
    Ok(())
}

/// The workspace with its brief and permissions, as of this build.
pub fn prepare(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir.join(".claude"))?;
    write_if_changed(&dir.join("CLAUDE.md"), BRIEF)?;
    write_if_changed(&dir.join("AGENTS.md"), BRIEF)?;
    write_if_changed(
        &dir.join(".claude/settings.json"),
        &(serde_json::to_string_pretty(&settings())? + "\n"),
    )
}

/// The sessions minus Claw's: it is the Claw tab, not a work session — no list row, no
/// "finished" notifications on every reply.
pub fn without_claw(rows: Vec<Session>, dir: &Path) -> Vec<Session> {
    rows.into_iter().filter(|s| !is_claw(s, dir)).collect()
}

/// Claw's own session: it runs in the workspace.
pub fn is_claw(s: &Session, dir: &Path) -> bool {
    s.cwd.as_deref().map(Path::new).is_some_and(|cwd| {
        cwd == dir
            || dir.canonicalize().is_ok_and(|workspace| {
                workspace == cwd || cwd.canonicalize().is_ok_and(|p| p == workspace)
            })
    })
}

/// Serialize find/start and restart across the CLI and both dashboards.
fn lock_workspace(dir: &Path) -> Result<std::fs::File> {
    std::fs::create_dir_all(dir)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".launch.lock"))?;
    file.lock()?;
    Ok(file)
}

fn tmux(args: &[&str]) -> Result<String> {
    let output = tools::tmux_cmd().args(args).output()?;
    if !output.status.success() {
        return Err(Error::Other(format!(
            "tmux: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_owned())
}

struct Running {
    id: String,
    marked: bool,
    cwd: String,
}

fn running(session: &str) -> Result<Option<Running>> {
    let target = format!("={session}");
    let status = tools::tmux_cmd()
        .args(["has-session", "-t", &target])
        .stderr(std::process::Stdio::null())
        .status()?;
    if !status.success() {
        return Ok(None);
    }
    let info = tmux(&[
        "display-message",
        "-p",
        "-t",
        &format!("{target}:"),
        "#{session_id}\t#{pane_current_path}",
    ])?;
    let Some((id, cwd)) = info.split_once('\t') else {
        return Err(Error::Other("tmux did not return Claw's session ID".into()));
    };
    let marked = tmux(&["show-options", "-qv", "-t", id, MARK])? == "1";
    Ok(Some(Running {
        id: id.into(),
        marked,
        cwd: cwd.into(),
    }))
}

fn occupied(session: &str) -> Error {
    Error::Other(format!(
        "a tmux session called `{session}` exists without Claw's mark"
    ))
}

fn start(
    session: &str,
    dir: &Path,
    preference: &Preference,
    cfg: &config::Config,
) -> Result<String> {
    let command = preference.launcher(&preference.harness.command_with(cfg));
    // new-session fails on a collision. Keep marking in the same tmux command queue, and
    // send the launcher to the returned pane ID so a reused session name cannot receive it.
    let pane = tmux(&[
        "new-session",
        "-d",
        "-s",
        session,
        "-c",
        &dir.to_string_lossy(),
        "-e",
        backend::SPAWN_SHELL_ENV,
        "-P",
        "-F",
        "#{pane_id}",
        ";",
        "set-option",
        "-t",
        &format!("={session}:"),
        MARK,
        "1",
    ])?;
    tmux(&[
        "send-keys",
        "-t",
        &pane,
        "-l",
        &command,
        ";",
        "send-keys",
        "-t",
        &pane,
        "Enter",
    ])?;
    backend::accept_workspace_trust(preference.harness, &pane);
    if tmux(&["display-message", "-p", "-t", &pane, "#{pane_dead}"])
        .as_deref()
        .ok()
        != Some("0")
    {
        return Err(Error::Other(format!(
            "{} exited while starting Claw",
            preference.harness.label()
        )));
    }
    Ok(session.into())
}

/// Whether a marked Claw session has already been started, for reattaching after a switch.
pub(crate) fn is_running() -> bool {
    running(SESSION).is_ok_and(|s| s.is_some_and(|s| s.marked))
}

/// The bookmark is written after the shared editor successfully opens the journal.
pub fn saved_chat(dir: &Path) -> Option<String> {
    let key = std::fs::read_to_string(dir.join(".shared-chat")).ok()?;
    (key.len() == 64
        && key
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        && crate::core::chat_activity::chat_dir()
            .join(format!("{key}.sqlite3"))
            .is_file())
    .then_some(key)
}

/// Attach the shared operator editor. Keep an existing native turn visible until
/// it finishes, so migrating a conversation never interrupts work or an approval.
pub(crate) fn dashboard_target() -> Result<String> {
    let dir = dir();
    let _guard = lock_workspace(&dir)?;
    prepare(&dir)?;
    if let Some(shared) = running(SHARED_SESSION)? {
        if tmux(&["show-options", "-qv", "-t", &shared.id, SHARED_MARK])? != "1" {
            return Err(occupied(SHARED_SESSION));
        }
        return Ok(SHARED_SESSION.into());
    }
    let mut source = None;
    if saved_chat(&dir).is_none()
        && let Some(native) = running(SESSION)?
    {
        if !native.marked && Path::new(&native.cwd).canonicalize()? != dir.canonicalize()? {
            return Err(occupied(SESSION));
        }
        let pane = tmux(&[
            "display-message",
            "-p",
            "-t",
            &format!("{}:", native.id),
            "#{pane_id}",
        ])?;
        let sessions = crate::core::discovery::discover_checked().map_err(Error::Other)?;
        let Some(row) = sessions.into_iter().find(|r| {
            is_claw(r, &dir)
                && r.tmux_session.as_deref() == Some(SESSION)
                && r.handle.as_deref() == Some(pane.as_str())
        }) else {
            return Ok(SESSION.into());
        };
        if matches!(row.status.as_str(), "busy" | "waiting") || row.session_id.is_none() {
            return Ok(SESSION.into());
        }
        source = row.session_id;
    }
    let exe = std::env::current_exe()?;
    let mut cmd = tools::tmux_cmd();
    cmd.args(["new-session", "-d", "-s", SHARED_SESSION, "-c"])
        .arg(&dir)
        .arg(exe)
        .args(["--local", "chat", "--claw"]);
    if let Some(id) = source {
        cmd.arg(id);
    }
    let output = cmd
        .args([
            ";",
            "set-option",
            "-t",
            &format!("={SHARED_SESSION}:"),
            SHARED_MARK,
            "1",
        ])
        .output()?;
    if !output.status.success() {
        return Err(Error::Other(
            String::from_utf8_lossy(&output.stderr).trim().into(),
        ));
    }
    Ok(SHARED_SESSION.into())
}

/// Prepare Claw's workspace, then reuse its running session or start one.
pub fn find_or_start() -> Result<String> {
    let dir = dir();
    let _guard = lock_workspace(&dir)?;
    prepare(&dir)?;
    if let Some(running) = running(SESSION)? {
        if !running.marked {
            // Adopt legacy Claw sessions on attach, using the same workspace check as discovery.
            if Path::new(&running.cwd).canonicalize().ok() != Some(dir.canonicalize()?) {
                return Err(occupied(SESSION));
            }
            tmux(&["set-option", "-t", &running.id, MARK, "1"])?;
        }
        return Ok(SESSION.into());
    }
    let cfg = config::load_from(&config::path()).config;
    start(SESSION, &dir, &Preference::from_config(&cfg), &cfg)
}

/// Persist the choice and replace the marked Claw session in its existing workspace.
pub fn restart_on(harness: Harness, model: Option<String>) -> Result<String> {
    let dir = dir();
    restart(SESSION, &dir, &config::path(), harness, model)
}

fn restart(
    session: &str,
    dir: &Path,
    path: &Path,
    harness: Harness,
    model: Option<String>,
) -> Result<String> {
    if !HARNESSES.contains(&harness) {
        return Err(Error::Other("Claw supports claude or codex".into()));
    }
    let model = model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty());
    let _guard = lock_workspace(dir)?;
    let running = running(session)?;
    if running.as_ref().is_some_and(|s| !s.marked) {
        return Err(occupied(session));
    }
    let cfg = config::load_from(path).config;
    if !harness::info_with(harness, &cfg, false).installed {
        return Err(Error::Other(format!(
            "{} launcher was not found",
            harness.label()
        )));
    }
    prepare(dir)?;
    let preference = Preference { harness, model };
    config::patch_many_at(
        path,
        [
            ("claw.harness", serde_json::json!(preference.harness)),
            ("claw.model", serde_json::json!(preference.model)),
        ],
    )?;
    if let Some(running) = running {
        tmux(&["kill-session", "-t", &running.id])?;
    }
    start(session, dir, &preference, &cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_workspace_gets_its_brief_and_permissions() {
        let d = tempfile::tempdir().unwrap();
        let ws = d.path().join("claw");
        prepare(&ws).unwrap();
        let brief = std::fs::read_to_string(ws.join("CLAUDE.md")).unwrap();
        assert_eq!(
            std::fs::read_to_string(ws.join("AGENTS.md")).unwrap(),
            brief
        );
        for cmd in [
            "bearclaw todo set --session",
            "bearclaw sticky set --session",
            "bearclaw remind add",
            "bearclaw remind snooze",
            "bearclaw peek",
            "bearclaw send",
        ] {
            assert!(brief.contains(cmd), "{cmd}: {brief}");
        }
        let settings: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(ws.join(".claude/settings.json")).unwrap(),
        )
        .unwrap();
        assert!(
            settings["permissions"]["allow"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "Bash(bearclaw:*)")
        );
        // Your own additions are yours: prepare never touches them.
        std::fs::write(ws.join("CLAUDE.local.md"), "mine").unwrap();
        prepare(&ws).unwrap();
        assert_eq!(
            std::fs::read_to_string(ws.join("CLAUDE.local.md")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn the_brief_explains_the_dashboard_to_the_user() {
        // Claw can answer "how do I open a new session / switch tabs / go back" without guessing.
        for bit in [
            "Tab", "Shift", "Ctrl+L", "`c`", "`d`", "`n`", "Enter", "tabs",
        ] {
            assert!(BRIEF.contains(bit), "brief should mention {bit}");
        }
    }

    #[test]
    fn claw_runs_on_claude_codes_own_default_model() {
        // A shell-wide ANTHROPIC_MODEL (set for work sessions) must not pick Claw's model.
        // `exec`: when Claude exits, the shell goes with it and the session ends, so the
        // dashboard sees a dead Claw and starts a new one.
        assert_eq!(
            Preference::default().launcher("claude --dangerously-skip-permissions"),
            "exec env -u ANTHROPIC_MODEL claude --dangerously-skip-permissions"
        );
    }

    #[test]
    fn claw_launches_codex_with_its_own_model_and_permissions() {
        let p = Preference {
            harness: Harness::Codex,
            model: Some("example/model".into()),
        };
        let expected =
            "exec codex --dangerously-bypass-approvals-and-sandbox --model 'example/model'";
        assert_eq!(p.launcher("codex"), expected);
        assert_eq!(
            p.launcher("codex --dangerously-bypass-approvals-and-sandbox"),
            expected
        );
    }

    #[test]
    fn config_defaults_and_bad_claw_settings_leave_other_keys_intact() {
        let settings = |raw| {
            let config: config::Config = serde_json::from_value(raw).unwrap();
            assert_eq!(config.self_name(), "laptop");
            Preference::from_config(&config)
        };
        for claw in [
            serde_json::Value::Null,
            serde_json::json!({"harness":"pi","model":"some-pi-model"}),
            serde_json::json!(42),
        ] {
            assert_eq!(
                settings(serde_json::json!({"self":"laptop","claw":claw})),
                Preference::default()
            );
        }
        assert_eq!(
            settings(
                serde_json::json!({"self":"laptop","claw":{"harness":"codex","model":" example-model "}})
            ),
            Preference {
                harness: Harness::Codex,
                model: Some("example-model".into())
            },
        );
    }

    #[test]
    fn claw_is_left_out_of_the_rows() {
        let ws = std::path::Path::new("/tmp/state/claw");
        let at = |cwd: &str| crate::core::discovery::Session {
            cwd: Some(cwd.into()),
            ..Default::default()
        };
        let mut codex_claw = at("/tmp/state/claw");
        codex_claw.harness = Harness::Codex;
        let rows = without_claw(vec![at("/tmp/state/claw"), codex_claw, at("/tmp/work")], ws);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].cwd.as_deref(), Some("/tmp/work"));
    }

    #[test]
    fn the_claw_session_is_recognised_by_its_directory() {
        let ws = std::path::Path::new("/tmp/state/claw");
        let at = |cwd: &str| crate::core::discovery::Session {
            cwd: Some(cwd.into()),
            ..Default::default()
        };
        assert!(is_claw(&at("/tmp/state/claw"), ws));
        assert!(is_claw(&at("/tmp/state/claw/"), ws));
        assert!(!is_claw(&at("/tmp/state/clawed"), ws));
    }
}
