//! Claw’s workspace, lifecycle and saved harness preference.

use std::io::{BufRead, Write};

use crate::core::claw;
use crate::core::harness::Harness;
use crate::error::{Error, Result};

#[derive(clap::Subcommand, Debug, Clone)]
pub enum ClawAction {
    /// Find Claw's tmux session, or start it in its workspace; prints the tmux session
    Start {
        /// `{ "session": <tmux session>, "dir": <workspace> }`
        #[arg(long)]
        json: bool,
    },
    /// Print Claw's workspace (the session runs there)
    Path,
    /// Show the saved harness and model, or switch Claw to a fresh session
    Harness {
        #[arg(value_enum)]
        harness: Option<ClawHarness>,
        #[arg(long, requires = "harness")]
        model: Option<String>,
        #[arg(short, long, requires = "harness")]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
}

#[derive(clap::ValueEnum, Debug, Clone, Copy)]
pub enum ClawHarness {
    Claude,
    Codex,
}

pub fn run(action: &ClawAction) -> Result<()> {
    match action {
        ClawAction::Start { json } => {
            let session = claw::find_or_start()?;
            if *json {
                let out = serde_json::json!({ "session": session, "dir": claw::dir() });
                println!("{out}");
            } else {
                println!("{session}");
            }
            Ok(())
        }
        ClawAction::Harness {
            harness,
            model,
            yes,
            json,
        } => {
            if let Some(harness) = harness {
                let harness = match harness {
                    ClawHarness::Claude => Harness::Claude,
                    ClawHarness::Codex => Harness::Codex,
                };
                let model = super::commands::clean_model(model.as_deref().unwrap_or_default())?;
                if crate::core::hosts::dry_run() {
                    println!("Restart Claw on {harness}");
                    return Ok(());
                }
                if !*yes && !confirm_restart(harness)? {
                    return Ok(());
                }
                claw::restart_on(harness, model)?;
            }
            let preference = claw::Preference::load();
            if *json {
                println!("{}", serde_json::to_string(&preference)?);
            } else {
                match preference.model {
                    Some(model) => println!("{} ({model})", preference.harness),
                    None => println!("{}", preference.harness),
                }
            }
            Ok(())
        }
        ClawAction::Path => {
            println!("{}", claw::dir().display());
            Ok(())
        }
    }
}

fn confirm_restart(harness: Harness) -> Result<bool> {
    let no_tty = || Error::Other("no terminal to confirm on (use -y)".into());
    if crate::core::tools::env_flag("BEARCLAW_NO_TTY") {
        return Err(no_tty());
    }
    let tty = if cfg!(windows) { "CON" } else { "/dev/tty" };
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(tty)
        .map_err(|_| no_tty())?;
    let mut out = &tty;
    write!(
        out,
        "End the current Claw session and start fresh on {}? [y/N] ",
        harness.label()
    )?;
    out.flush()?;
    let mut answer = String::new();
    std::io::BufReader::new(&tty).read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}
