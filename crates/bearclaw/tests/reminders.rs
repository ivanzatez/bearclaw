// `bearclaw remind` against a temp reminders file: add (with a time and a link), list --json,
// snooze, done, ack, rm, and the input the CLI refuses.
mod common;

use common::{Env, stderr, stdout};

fn cmd(env: &Env) -> assert_cmd::Command {
    let mut c = env.cmd();
    c.env("BEARCLAW_REMINDERS_FILE", env.path("reminders.json"))
        .env("HOME", env.dir.path())
        .timeout(std::time::Duration::from_secs(20));
    c
}

fn items(env: &Env) -> Vec<serde_json::Value> {
    let out = cmd(env)
        .args(["remind", "list", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["items"]
        .as_array()
        .unwrap()
        .clone()
}

fn ok(env: &Env, args: &[&str]) -> bool {
    cmd(env).args(args).output().unwrap().status.success()
}

#[test]
fn remind_round_trip_through_the_cli() {
    let env = Env::new();
    // Refused: empty text, a non-web link, a time it can't read.
    assert!(!ok(&env, &["remind", "add", " "]));
    assert!(!ok(&env, &["remind", "add", "x", "--link", "file:///etc"]));
    assert!(!ok(&env, &["remind", "add", "x", "--at", "whenever"]));

    // Add one with a time and a task link (--task is the documented alias of --link), and a dateless one.
    assert!(ok(
        &env,
        &[
            "remind",
            "add",
            "Ship it",
            "--at",
            "+1h",
            "--task",
            "https://app.example/t/7"
        ]
    ));
    assert!(ok(&env, &["remind", "add", "Someday"]));

    let all = items(&env);
    assert_eq!(all.len(), 2);
    let ship = all.iter().find(|r| r["text"] == "Ship it").unwrap();
    assert_eq!(ship["link"], "https://app.example/t/7");
    assert!(ship["dueMs"].as_i64().unwrap() > ship["createdMs"].as_i64().unwrap());
    let someday = all.iter().find(|r| r["text"] == "Someday").unwrap();
    assert!(
        someday.get("dueMs").is_none(),
        "a dateless reminder has no dueMs"
    );

    let id = ship["id"].as_i64().unwrap();
    let before = ship["dueMs"].as_i64().unwrap();
    // Snooze pushes the due time out; it needs --for or --until.
    assert!(ok(
        &env,
        &["remind", "snooze", &id.to_string(), "--for", "2h"]
    ));
    let after = items(&env)
        .iter()
        .find(|r| r["id"].as_i64() == Some(id))
        .unwrap()["dueMs"]
        .as_i64()
        .unwrap();
    assert!(after > before);
    assert!(!ok(&env, &["remind", "snooze", &id.to_string()]));

    // Done, ack, and the plain list prints the text.
    assert!(ok(&env, &["remind", "done", &id.to_string()]));
    assert_eq!(
        items(&env)
            .iter()
            .find(|r| r["id"].as_i64() == Some(id))
            .unwrap()["done"],
        true
    );
    assert!(ok(&env, &["remind", "ack"]));
    let out = cmd(&env).args(["remind"]).output().unwrap();
    assert!(stdout(&out).contains("Someday"), "{}", stdout(&out));

    // Remove; removing it again fails.
    assert!(ok(&env, &["remind", "rm", &id.to_string()]));
    assert_eq!(items(&env).len(), 1);
    assert!(!ok(&env, &["remind", "rm", &id.to_string()]));
}
