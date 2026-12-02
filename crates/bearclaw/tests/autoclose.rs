//! Auto-close of a finished delegated session, against a *private* tmux server (its own
//! `TMUX_TMPDIR`) so the user's real sessions are never visible, let alone killed.
//!
//! One `#[test]` only: it sets process-wide env (`TMUX_TMPDIR`, the results dir) that the in-process
//! `delegation::*` calls read, so it must not run beside another test in this binary.

use std::process::Command;

use bearclaw::core::delegation;
use bearclaw::core::discovery::{Backend, Session};
use bearclaw::core::harness::Harness;

/// A detached throwaway session on the private server; killed with the server at the end.
fn new_session(tmux: &str, name: &str) {
    let ok = Command::new(tmux)
        .args(["new-session", "-d", "-s", name])
        .status()
        .unwrap()
        .success();
    assert!(ok, "could not start throwaway session {name}");
}

fn set_opt(tmux: &str, name: &str, opt: &str, val: &str) {
    let _ = Command::new(tmux)
        .args(["set-option", "-t", name, opt, val])
        .status();
}

fn has_session(tmux: &str, name: &str) -> bool {
    Command::new(tmux)
        .args(["has-session", "-t", name])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn sess(tmux_session: &str) -> Session {
    Session {
        harness: Harness::Codex,
        status: "idle".into(),
        backend: Backend::Tmux,
        tmux_session: Some(tmux_session.into()),
        delegated_from: Some("work-x".into()),
        ..Default::default()
    }
}

#[test]
fn a_finished_delegated_session_saves_its_answer_and_closes() {
    let Some(tmux) = bearclaw::core::tools::find_binary("tmux") else {
        return; // tmux absent: pass vacuously, like the other tmux tests.
    };
    let tmux = tmux.to_string_lossy().into_owned();
    let tmp = tempfile::tempdir().unwrap();
    let tmuxdir = tmp.path().join("tmux");
    let results = tmp.path().join("results");
    std::fs::create_dir_all(&tmuxdir).unwrap();

    // The in-process delegation calls read these from the environment; scope tmux to a private
    // server so nothing here can see or touch a real session.
    // SAFETY: this is the only test in this binary, so no other thread reads the env meanwhile.
    unsafe {
        std::env::set_var("TMUX_TMPDIR", &tmuxdir);
        std::env::set_var("BEARCLAW_DELEGATE_RESULTS_DIR", &results);
        std::env::remove_var("TMUX");
        std::env::remove_var("TMUX_PANE");
    }

    // Kill the private server (and every throwaway session on it) however the test ends.
    struct Server<'a>(&'a str);
    impl Drop for Server<'_> {
        fn drop(&mut self) {
            let _ = Command::new(self.0).arg("kill-server").status();
        }
    }
    let _server = Server(&tmux);

    // A finished Codex session: its transcript ends with an assistant message.
    let transcript = tmp.path().join("rollout.jsonl");
    std::fs::write(
        &transcript,
        r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"do it"}]}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"AUTO-CLOSE-OK"}]}}
"#,
    )
    .unwrap();

    // A plain finished delegated session is captured and closed.
    new_session(&tmux, "bearclaw-test-ac");
    set_opt(
        &tmux,
        "bearclaw-test-ac",
        "@bearclaw_delegated_from",
        "work-x",
    );
    let mut s = sess("bearclaw-test-ac");
    s.transcript = Some(transcript.to_string_lossy().into_owned());

    assert!(
        delegation::may_autoclose(&s),
        "a clean finished child may close"
    );
    let answer = delegation::capture_and_close(&s);
    assert_eq!(answer.as_deref(), Some("AUTO-CLOSE-OK"));
    assert!(
        !has_session(&tmux, "bearclaw-test-ac"),
        "the session should be killed"
    );
    // The saved answer survives the close, so `delegate result` still has it.
    assert_eq!(
        delegation::load_result("bearclaw-test-ac").as_deref(),
        Some("AUTO-CLOSE-OK")
    );

    // A kept session is never auto-closed.
    new_session(&tmux, "bearclaw-test-keep");
    set_opt(&tmux, "bearclaw-test-keep", "@bearclaw_keep", "1");
    assert!(
        !delegation::may_autoclose(&sess("bearclaw-test-keep")),
        "a --keep session must not close"
    );
    assert!(has_session(&tmux, "bearclaw-test-keep"));

    // A session the user has opened/attached (touched) is never auto-closed.
    new_session(&tmux, "bearclaw-test-touched");
    set_opt(&tmux, "bearclaw-test-touched", "@bearclaw_touched", "1");
    assert!(
        !delegation::may_autoclose(&sess("bearclaw-test-touched")),
        "a touched session must not close"
    );
}
