//! The last harness + model picked when starting a session, so every picker (the dashboard's `c`
//! and PR review `R`) defaults to it. A tiny state file, owned by the dashboard — the web keeps its
//! own last choice in the browser, which is per-device anyway.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::core::harness::Harness;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SpawnPref {
    /// The harness id last chosen (`claude` | `codex` | `pi`).
    pub harness: String,
    /// The model id last chosen per harness (empty = that harness's own default).
    pub models: BTreeMap<String, String>,
}

/// `$BEARCLAW_SPAWN_PREF_FILE`, else `${XDG_STATE_HOME:-~/.local/state}/bearclaw/spawn-pref.json`.
pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("BEARCLAW_SPAWN_PREF_FILE").filter(|p| !p.is_empty()) {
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
        .join("bearclaw/spawn-pref.json")
}

pub fn load() -> SpawnPref {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// The last harness, when it still parses; else Claude.
pub fn last_harness() -> Harness {
    Harness::parse(&load().harness).unwrap_or_default()
}

/// The last model for `harness` (empty = its default).
pub fn last_model(harness: Harness) -> String {
    load().models.get(harness.id()).cloned().unwrap_or_default()
}

/// Remember `(harness, model)` as the default for next time. Best effort — a picker must not fail
/// because the state dir is unwritable.
pub fn remember(harness: Harness, model: &str) {
    let mut pref = load();
    pref.harness = harness.id().to_string();
    pref.models
        .insert(harness.id().to_string(), model.trim().to_string());
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(&pref) {
        let _ = crate::core::brief::write_private(&p, &(text + "\n"));
    }
}

/// `BEARCLAW_SPAWN_PREF_FILE` is process-global, so any test that sets it must hold this first — both
/// to serialise against the others and so none ever reads or writes the developer's real state file.
#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_per_harness_and_defaults_to_claude() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("spawn-pref.json");
        // SAFETY: TEST_ENV_LOCK serialises every test that touches this var, so the set/remove pair
        // never races another reader, and the var scopes the state file to the tempdir meanwhile.
        unsafe { std::env::set_var("BEARCLAW_SPAWN_PREF_FILE", &file) };
        assert_eq!(last_harness(), Harness::Claude);
        remember(Harness::Codex, "gpt-6.2-sol");
        remember(Harness::Claude, "opus");
        assert_eq!(last_harness(), Harness::Claude);
        assert_eq!(last_model(Harness::Codex), "gpt-6.2-sol");
        assert_eq!(last_model(Harness::Claude), "opus");
        assert_eq!(last_model(Harness::Pi), "");
        unsafe { std::env::remove_var("BEARCLAW_SPAWN_PREF_FILE") };
    }
}
