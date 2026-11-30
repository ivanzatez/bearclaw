// `bearclaw analysis save` writes a job into the config and its prompt file, and `analysis list
// --json` reads it back with the right shape.
mod common;

use common::{Env, stderr};

fn cmd(env: &Env) -> assert_cmd::Command {
    let mut c = env.cmd();
    c.env("HOME", env.dir.path())
        .env("BEARCLAW_ANALYSIS_SEEN_FILE", env.path("seen.json"))
        .timeout(std::time::Duration::from_secs(20));
    c
}

#[test]
fn analysis_save_writes_the_config_and_the_prompt_file() {
    let env = Env::new();
    let out = cmd(&env)
        .args([
            "analysis",
            "save",
            "--name",
            "nightly",
            "--schedule",
            "0 10 * * 1",
            "--dir",
            "/tmp",
            "--model",
            "opus",
            "--prompt-stdin",
        ])
        .write_stdin("Run the nightly analysis.\n")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));

    // The job is in the config, with the unattended launcher filled in.
    let cfg = env.read_config();
    let job = &cfg["jobs"]["nightly"];
    assert_eq!(job["schedule"], "0 10 * * 1");
    assert_eq!(job["dir"], "/tmp");
    assert_eq!(job["model"], "opus");
    assert_eq!(job["enabled"], true);
    assert_eq!(job["command"], "claude --dangerously-skip-permissions");

    // The prompt file was written beside the config.
    let prompt = std::fs::read_to_string(env.path("analyses/nightly.md")).unwrap();
    assert_eq!(prompt, "Run the nightly analysis.\n");

    // `analysis list --json` reads it back.
    let list = cmd(&env)
        .args(["analysis", "list", "--json"])
        .output()
        .unwrap();
    assert!(list.status.success(), "{}", stderr(&list));
    let v: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    assert_eq!(v["analyses"][0]["name"], "nightly");
    assert_eq!(v["analyses"][0]["scheduleText"], "At 10:00, on Mon");
    assert_eq!(v["analyses"][0]["unread"], false);

    // Editing again preserves the command and flips enabled.
    let out = cmd(&env)
        .args([
            "analysis",
            "save",
            "--name",
            "nightly",
            "--schedule",
            "0 9 * * *",
            "--dir",
            "/tmp",
            "--disabled",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let cfg = env.read_config();
    assert_eq!(cfg["jobs"]["nightly"]["schedule"], "0 9 * * *");
    assert_eq!(cfg["jobs"]["nightly"]["enabled"], false);
    assert_eq!(
        cfg["jobs"]["nightly"]["command"],
        "claude --dangerously-skip-permissions"
    );
    // model cleared (no --model this time).
    assert!(cfg["jobs"]["nightly"].get("model").is_none());
}
