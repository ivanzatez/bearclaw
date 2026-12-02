//! `bearclaw skill install|show` — the Claude Code skill (and the Codex AGENTS block) embedded in
//! the binary.

use std::path::PathBuf;

use crate::error::{Error, Result};

/// The Claude Code skill text, embedded at build time.
pub const CONTENT: &str = include_str!("../../SKILL.md");
/// The Codex-facing instructions (installed into `$CODEX_HOME/AGENTS.md` as a managed block).
pub const CODEX_CONTENT: &str = include_str!("../../AGENTS.md");
const TOOL: &str = "bearclaw";
const CODEX_BEGIN: &str = "<!-- BEGIN bearclaw (managed by `bearclaw skill install`) -->";
const CODEX_END: &str = "<!-- END bearclaw -->";

#[derive(clap::Subcommand, Debug, Clone)]
pub enum SkillAction {
    /// Install the Claude Code skill to ~/.claude/skills/bearclaw/, and the Codex instructions to
    /// $CODEX_HOME/AGENTS.md (when Codex is set up on this machine)
    Install {
        /// Overwrite an existing, different SKILL.md
        #[arg(long)]
        force: bool,
    },
    /// Print the skill to stdout (`--codex` prints the Codex AGENTS instructions instead)
    Show {
        /// Print the Codex-facing instructions instead of the Claude Code skill
        #[arg(long)]
        codex: bool,
    },
}

pub fn run(action: &SkillAction) -> Result<()> {
    match action {
        SkillAction::Show { codex } => {
            print!("{}", if *codex { CODEX_CONTENT } else { CONTENT });
            Ok(())
        }
        SkillAction::Install { force } => {
            install(*force)?;
            // Also teach Codex, so delegating to it (and back) works from either side. Best effort:
            // a Codex that isn't set up here just means no AGENTS.md to write.
            install_codex()?;
            Ok(())
        }
    }
}

fn install(force: bool) -> Result<PathBuf> {
    let dir = crate::core::tools::home_dir()
        .ok_or_else(|| Error::Other("cannot determine home directory".into()))?
        .join(".claude")
        .join("skills")
        .join(TOOL);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("SKILL.md");
    if path.exists() && !force {
        let existing = std::fs::read_to_string(&path)?;
        if existing == CONTENT {
            println!("Already up to date: {}", path.display());
            return Ok(path);
        }
        return Err(Error::Other(format!(
            "{} already exists (use --force to overwrite)",
            path.display()
        )));
    }
    std::fs::write(&path, CONTENT)?;
    println!("Installed: {}", path.display());
    Ok(path)
}

/// Write the Codex instructions as a managed block in `$CODEX_HOME/AGENTS.md`, preserving whatever
/// else the file holds. Idempotent: the block between the markers is replaced, the rest is kept.
/// Skipped (not an error) when this machine has no Codex home to write into.
fn install_codex() -> Result<()> {
    let home = crate::core::harness::codex_home();
    // Only when Codex is actually set up here (its home exists); don't conjure a ~/.codex otherwise.
    if !home.is_dir() {
        return Ok(());
    }
    let path = home.join("AGENTS.md");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let merged = merge_codex_block(&existing);
    if merged == existing {
        println!("Already up to date: {}", path.display());
        return Ok(());
    }
    std::fs::write(&path, &merged)?;
    println!("Installed: {}", path.display());
    Ok(())
}

/// Replace (or append) the bearclaw block in an existing AGENTS.md body, keeping the user's own
/// content around it.
fn merge_codex_block(existing: &str) -> String {
    let block = format!("{CODEX_BEGIN}\n{}\n{CODEX_END}", CODEX_CONTENT.trim_end());
    // Drop any previous bearclaw block (and the whitespace around it).
    let without = strip_codex_block(existing);
    let rest = without.trim_end();
    if rest.is_empty() {
        format!("{block}\n")
    } else {
        format!("{rest}\n\n{block}\n")
    }
}

/// `existing` with the first `BEGIN…END` bearclaw block removed, if present.
fn strip_codex_block(existing: &str) -> String {
    match (existing.find(CODEX_BEGIN), existing.find(CODEX_END)) {
        (Some(b), Some(e)) if e > b => {
            let after = &existing[e + CODEX_END.len()..];
            format!("{}{}", &existing[..b], after)
        }
        _ => existing.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merging_the_block_preserves_user_content_and_is_idempotent() {
        let user = "# My AGENTS\n\nSome house rules.\n";
        let once = merge_codex_block(user);
        assert!(once.starts_with("# My AGENTS"));
        assert!(once.contains("Some house rules."));
        assert!(once.contains(CODEX_BEGIN) && once.contains(CODEX_END));
        assert!(once.contains("bearclaw delegate"));
        // Running it again changes nothing (replaces its own block).
        let twice = merge_codex_block(&once);
        assert_eq!(once, twice);
        // Exactly one block.
        assert_eq!(twice.matches(CODEX_BEGIN).count(), 1);
    }

    #[test]
    fn merging_into_an_empty_file_writes_just_the_block() {
        let out = merge_codex_block("");
        assert!(out.starts_with(CODEX_BEGIN));
        assert!(out.trim_end().ends_with(CODEX_END));
    }
}
