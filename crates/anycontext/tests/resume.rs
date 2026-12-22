//! Exercise the installed shell functions, real parsers, archive and process boundary.
#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

const CASES: &[(&str, &str, &str, &str, &str, &str)] = &[
    (
        "claude",
        "happy",
        "claude/happy.jsonl",
        ".claude/projects/demo/happy.jsonl",
        "Add a README",
        "Creating README.md",
    ),
    (
        "codex",
        "1f2e3d4c-5b6a-7980-aabb-ccddeeff0011",
        "codex/happy.jsonl",
        ".codex/sessions/happy.jsonl",
        "Refactor the config loader",
        "Starting with config.rs",
    ),
    (
        "copilot",
        "0f0f0f0f-aaaa-bbbb-cccc-121212121212",
        "copilot/0f0f0f0f-aaaa-bbbb-cccc-121212121212/events.jsonl",
        ".copilot/session-state/0f0f0f0f-aaaa-bbbb-cccc-121212121212/events.jsonl",
        "Fix the failing unit test",
        "The assertion expected 2",
    ),
    (
        "gemini",
        "5e5e5e5e-1111-2222-3333-444444444444",
        "gemini/session-2026-01-05T08-00-00.json",
        ".gemini/tmp/demo/chats/session-demo.json",
        "Summarize the architecture",
        "three layers",
    ),
];

fn setup(home: &Path) {
    for &(bin, _, fixture, dest, ..) in CASES {
        let path = home.join(dest);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(Path::new("tests/fixtures/sessions").join(fixture), path).unwrap();
        let exe = home.join(bin);
        fs::write(&exe, "#!/bin/sh\nprintf '%s\\0' \"$0\" \"$@\"\n").unwrap();
        fs::set_permissions(exe, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn run(home: &Path, script: &str, success: bool) -> String {
    let cli = Path::new(env!("CARGO_BIN_EXE_anycontext"));
    let out = Command::new("bash")
        .env_clear()
        .env("HOME", home)
        .env(
            "PATH",
            format!(
                "{}:{}:/bin:/usr/bin",
                home.display(),
                cli.parent().unwrap().display()
            ),
        )
        .current_dir(home)
        .arg("-c")
        .arg(format!("eval \"$(anycontext session shell)\"\n{script}"))
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{script}: {out:?}");
    String::from_utf8(if success { out.stdout } else { out.stderr }).unwrap()
}

#[test]
fn all_pairs_recover_the_right_task_and_progress_before_and_after_source_loss() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    setup(home);
    for archived in [false, true] {
        for &(source, id, _, _, task, progress) in CASES {
            for &(target, ..) in CASES {
                let output = run(home, &format!("{target} resume {id}"), true);
                let args: Vec<_> = output.split_terminator('\0').collect();
                assert_eq!(Path::new(args[0]), home.join(target));
                if source == target && !archived {
                    assert_eq!(
                        args[1..],
                        [
                            if target == "codex" {
                                "resume"
                            } else {
                                "--resume"
                            },
                            id
                        ]
                    );
                    continue;
                }
                let flags: &[&str] = match target {
                    "gemini" => &["--prompt-interactive"],
                    "copilot" => &["--interactive"],
                    _ => &[],
                };
                assert_eq!(&args[1..args.len() - 1], flags);
                let prompt = args.last().unwrap();
                for fact in [id, task, progress] {
                    assert!(prompt.contains(fact), "{fact} missing in {prompt}");
                }
                for &(other, _, _, _, noise, _) in CASES {
                    if source != other {
                        assert!(!prompt.contains(noise));
                    }
                }
                for noise in ["1 failed", "cargo test", "Model switched"] {
                    assert!(!prompt.contains(noise));
                }
            }
        }
        if !archived {
            for &(_, _, _, path, ..) in CASES {
                fs::remove_file(home.join(path)).unwrap();
            }
        }
    }
}

#[test]
fn shell_preserves_other_commands_and_fails_closed_on_collisions() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    setup(home);
    assert!(run(home, "codex resume --last", true).ends_with("resume\0--last\0"));
    assert!(run(home, "claude 'two words' '$(exit 1)'", true).ends_with("two words\0$(exit 1)\0"));
    assert!(run(home, "gemini resume missing", false).contains("No live or archived"));
    fs::write(
        home.join(".codex/sessions/duplicate.jsonl"),
        r#"{"type":"session_meta","payload":{"id":"happy"}}"#,
    )
    .unwrap();
    assert!(run(home, "copilot resume happy", false).contains("Ambiguous"));
    let preview = run(
        home,
        "anycontext --format json session resume gemini happy --source claude",
        true,
    );
    let plan: serde_json::Value = serde_json::from_str(&preview).unwrap();
    assert_eq!(plan["source"], "claude-code");
    assert!(!home.join(".agents/sessions/archive/v2").exists());
}

#[test]
fn recovers_latest_decision_through_tool_noise_and_can_replay_prior_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    setup(home);
    let src = home.join(CASES[0].3);
    run(home, "codex resume happy", true);
    let key = fs::read_dir(home.join(".agents/sessions/archive/v2/claude-code"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    let mut text = fs::read_to_string(&src).unwrap();
    text.push_str(
        r#"{"type":"user","message":{"content":"Use port 8123 instead. Keep the database."}}
"#,
    );
    text.push_str(&r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"cmd":"excluded-secret"}}]}}
"#.repeat(20));
    fs::write(&src, text).unwrap();
    run(home, "anycontext session archive claude", true);
    fs::remove_file(src).unwrap();
    let latest = run(home, "codex resume happy", true);
    assert!(latest.contains("Use port 8123 instead. Keep the database."));
    assert!(!latest.contains("excluded-secret"));
    let pinned = run(
        home,
        &format!(
            "anycontext session resume codex {} --source claude --snapshot",
            key.to_str().unwrap()
        ),
        true,
    );
    assert!(pinned.contains("Creating README.md"));
    assert!(!pinned.contains("8123"));
}

#[test]
fn mismatched_transcripts_never_reach_the_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    setup(home);
    run(home, "anycontext session archive", true);
    let snapshot = |slug: &str| {
        fs::read_dir(home.join(".agents/sessions/archive/v2").join(slug))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    };
    let claude = snapshot("claude-code");
    let key = claude.file_name().unwrap().to_str().unwrap();
    fs::copy(
        snapshot("codex").join("session.json.zst"),
        claude.join("session.json.zst"),
    )
    .unwrap();
    let pinned = format!("anycontext session resume gemini {key} --source claude --snapshot");
    for command in [pinned.as_str(), "gemini resume happy"] {
        assert!(run(home, command, false).contains("Snapshot identity mismatch"));
    }
    fs::remove_file(home.join(CASES[0].3)).unwrap();
    assert!(run(home, "gemini resume happy", false).contains("Snapshot identity mismatch"));
}
