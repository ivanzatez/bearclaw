//! Run the local shared terminal chat with the same model catalog as the dashboard.
use crate::core::{
    claw, context, discovery,
    harness::{self, Harness},
};
use crate::error::{Error, Result};
use serde_json::json;
use std::path::PathBuf;
use std::process::Command;

pub fn run(
    target: Option<&str>,
    resume: Option<&str>,
    pick: bool,
    operator: bool,
    new: Option<&str>,
    model: Option<&str>,
) -> Result<i32> {
    if crate::core::hosts::dry_run() {
        println!("Would open shared chat");
        return Ok(0);
    }
    if !cfg!(unix) {
        return Err(Error::Other(
            "Shared terminal chat requires macOS or Linux".into(),
        ));
    }
    let workspace = operator.then(claw::dir);
    let bookmark = workspace.as_deref().and_then(claw::saved_chat);
    let source = if let Some(agent) = new {
        json!({"fresh":true,"agent":agent,"model":model,"cwd":std::env::current_dir()?})
    } else if let Some(id) = resume.or(bookmark.as_deref()) {
        json!({"id":id,"saved":true})
    } else if let Some(target) = target {
        let session = discovery::resolve(target).map_err(Error::Other)?;
        if workspace
            .as_deref()
            .is_some_and(|dir| !claw::is_claw(&session, dir))
        {
            return Err(Error::Other(
                "The selected conversation is outside the Claw workspace.".into(),
            ));
        }
        let standalone = session.is_standalone_chat();
        let id = session
            .session_id
            .ok_or_else(|| Error::Other("Session has no conversation yet".into()))?;
        if standalone {
            json!({"id":id,"saved":true})
        } else {
            let path = match session.harness {
                Harness::Claude => context::locate_transcript(
                    &discovery::claude_home(),
                    session.cwd.as_deref(),
                    &id,
                ),
                Harness::Codex => session.transcript.map(PathBuf::from),
                Harness::Pi => {
                    return Err(Error::Other("Shared chat supports Claude and Codex".into()));
                }
            };
            json!({"id":id, "cwd":session.cwd, "agent":session.harness, "path":path, "status":session.status})
        }
    } else if let Some(dir) = &workspace {
        let pref = claw::Preference::load();
        json!({"cwd":dir, "agent":pref.harness,"model":pref.model})
    } else {
        json!({"cwd":std::env::current_dir()?})
    };
    let config = json!({"source":source, "operatorWorkspace":workspace, "tmux":crate::core::tools::tmux(), "pick":pick, "binary":std::env::current_exe()?,
        "harnesses":[harness::info(Harness::Claude,true), harness::info(Harness::Codex,true)]});
    let status = Command::new("python3")
        .args([
            "-I",
            "-c",
            concat!(
                include_str!("../core/chat/import_history.py"),
                "\n",
                include_str!("../core/chat/continuity.py"),
                "\n",
                include_str!("../core/chat/chat.py"),
                "\n",
                include_str!("../core/chat/conversations.py"),
                "\n",
                include_str!("../core/chat/highlight.py"),
                "\n",
                include_str!("../core/chat/markdown.py"),
                "\n",
                include_str!("../core/chat/presentation.py"),
                "\n",
                include_str!("../core/chat/transport.py"),
                "\n",
                include_str!("../core/chat/reviews.py"),
                "\n",
                include_str!("../core/chat/terminal.py")
            ),
            &config.to_string(),
        ])
        .status()?;
    Ok(status.code().unwrap_or(1))
}
