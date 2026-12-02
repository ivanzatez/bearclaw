//! Exercise Claw through the CLI against a private tmux socket and temporary config.
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use common::{Env, stderr, stdout};
use serde_json::{Value, json};

const SESSION: &str = "bearclaw-test-claw";

struct Server {
    env: Env,
    tmux: String,
}

fn script(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

impl Server {
    fn new() -> Option<Self> {
        let tmux = bearclaw::core::tools::find_binary("tmux")?
            .display()
            .to_string();
        let env = Env::new();
        std::fs::create_dir(env.path("home")).unwrap();
        std::fs::create_dir(env.path("codex-home")).unwrap();
        // Keep the production name out of even this server. Pass options directly to tmux.
        script(
            &env.path("tmux-test"),
            r#"#!/bin/bash
args=()
for arg in "$@"; do
    case "$arg" in
        claw) arg=bearclaw-test-claw ;;
        =claw) arg==bearclaw-test-claw ;;
        =claw:) arg==bearclaw-test-claw: ;;
    esac
    args+=("$arg")
done
exec "$CLAW_TEST_TMUX" -S "$CLAW_TEST_SOCKET" -f /dev/null "${args[@]}"
"#,
        );
        for agent in ["claude", "codex"] {
            script(
                &env.path(agent),
                r#"#!/bin/bash
printf '%s\n' "${0##*/}" "${ANTHROPIC_MODEL:-unset}" "$@" > launcher.txt
printf 'for shortcuts\n'
exec -a "${0##*/}" /bin/sleep 120
"#,
            );
        }
        let agent_path = |name| env.path(name).display().to_string();
        env.write_config(&json!({
            "claude": agent_path("claude"),
            "harnesses": {"codex": {"command": agent_path("codex")}},
            "claw": {"future": "keep"},
            "unrelated": true,
        }));
        Some(Self { env, tmux })
    }

    fn tmux(&self, args: &[&str]) -> std::process::Output {
        Command::new(&self.tmux)
            .arg("-S")
            .arg(self.env.path("socket"))
            .args(["-f", "/dev/null"])
            .args(args)
            .env("HOME", self.env.path("home"))
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .output()
            .unwrap()
    }

    fn cmd(&self) -> assert_cmd::Command {
        let mut cmd = self.env.cmd();
        cmd.env("HOME", self.env.path("home"))
            .env("CLAUDE_CONFIG_DIR", self.env.path("home/.claude"))
            .env("CODEX_HOME", self.env.path("codex-home"))
            .env("PI_CODING_AGENT_DIR", self.env.path("home/.pi/agent"))
            .env("BEARCLAW_TMUX", self.env.path("tmux-test"))
            .env("BEARCLAW_CLAW_DIR", self.env.path("workspace"))
            .env("CLAW_TEST_TMUX", &self.tmux)
            .env("CLAW_TEST_SOCKET", self.env.path("socket"))
            .env("BEARCLAW_NO_TTY", "1")
            .env("ANTHROPIC_MODEL", "work-model")
            .env("SHELL", "/bin/bash")
            .env_remove("BEARCLAW_CMD")
            .env_remove("BEARCLAW_FIXTURE")
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .timeout(std::time::Duration::from_secs(30));
        cmd
    }

    fn pane(&self) -> String {
        let output = self.tmux(&[
            "display-message",
            "-p",
            "-t",
            SESSION,
            "#{session_created}:#{pane_pid}",
        ]);
        assert!(output.status.success(), "{}", stderr(&output));
        stdout(&output).trim().to_owned()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.tmux(&["kill-server"]);
    }
}

#[test]
fn switch_both_ways_in_the_same_workspace() {
    let Some(s) = Server::new() else { return };
    s.cmd()
        .args(["claw", "harness"])
        .assert()
        .success()
        .stdout("claude\n");
    s.cmd()
        .args(["claw", "start"])
        .assert()
        .success()
        .stdout("claw\n");
    let before = s.pane();
    let launch = s.env.path("workspace/launcher.txt");
    assert_eq!(std::fs::read_to_string(&launch).unwrap(), "claude\nunset\n");

    s.cmd()
        .args(["claw", "harness", "codex"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("use -y"));
    assert_eq!(s.pane(), before);

    s.cmd()
        .args(["claw", "harness", "codex", "--model", "example-model", "-y"])
        .assert()
        .success()
        .stdout("codex (example-model)\n");
    assert_ne!(s.pane(), before);
    assert_eq!(
        std::fs::read_to_string(&launch).unwrap(),
        "codex\nwork-model\n--dangerously-bypass-approvals-and-sandbox\n--model\nexample-model\n"
    );
    let cfg = s.env.read_config();
    assert_eq!(
        cfg["claw"],
        json!({"harness":"codex","model":"example-model","future":"keep"})
    );
    assert_eq!(cfg["unrelated"], true);
    assert!(s.env.path("workspace/AGENTS.md").exists());

    // Even with no Claude registry, discovery can see a fresh Codex pane without a transcript.
    let rows = s
        .cmd()
        .args(["list", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let rows: Vec<Value> = serde_json::from_slice(&rows).unwrap();
    assert!(
        rows.iter().any(|row| row["tmux_session"] == SESSION
            && row["harness"] == "codex"
            && row["status"] == "idle"),
        "{rows:?}"
    );

    s.cmd()
        .args(["claw", "harness", "claude", "-y"])
        .assert()
        .success()
        .stdout("claude\n");
    assert_eq!(std::fs::read_to_string(launch).unwrap(), "claude\nunset\n");
    assert_eq!(s.env.read_config()["claw"]["model"], Value::Null);

    let before = s.pane();
    s.cmd()
        .args(["config", "set", "claw.harness", "codex"])
        .assert()
        .success();
    s.cmd().args(["claw", "start"]).assert().success();
    assert_eq!(s.pane(), before);
    assert!(s.tmux(&["kill-session", "-t", SESSION]).status.success());
    s.cmd().args(["claw", "start"]).assert().success();
    assert!(
        std::fs::read_to_string(s.env.path("workspace/launcher.txt"))
            .unwrap()
            .starts_with("codex\n")
    );
}

#[test]
fn unmarked_session_is_left_running_and_config_is_unchanged() {
    let Some(s) = Server::new() else { return };
    let output = s.tmux(&["new-session", "-d", "-s", SESSION, "sleep 120"]);
    assert!(output.status.success(), "{}", stderr(&output));
    // A server-wide value does not count as a mark on this session.
    assert!(
        s.tmux(&["set-option", "-g", "@bearclaw_claw", "1"])
            .status
            .success()
    );
    let before = s.pane();
    s.cmd()
        .args(["claw", "harness", "codex", "-y"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("without Claw's mark"));
    assert_eq!(s.pane(), before);
    assert_eq!(s.env.read_config()["claw"], json!({"future":"keep"}));
}
