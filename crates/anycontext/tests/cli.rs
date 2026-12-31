//! CLI integration tests pinning the `--format json` contract.
//!
//! Every json-emitting subcommand must write exactly one JSON document to
//! stdout — human progress lines belong on stderr or behind the human format.
//! Each test runs against a throwaway HOME so no real user state is touched.

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command as StdCommand;

use assert_cmd::Command;

fn anycontext(home: &Path) -> Command {
    let mut cmd = Command::cargo_bin("anycontext").unwrap();
    cmd.env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .current_dir(home);
    cmd
}

/// Parse stdout as a single JSON document. Fails when human output leaks in.
fn stdout_json(stdout: &[u8]) -> serde_json::Value {
    let s = std::str::from_utf8(stdout).expect("stdout is not UTF-8");
    serde_json::from_str(s)
        .unwrap_or_else(|e| panic!("stdout is not a single JSON document: {e}\n---\n{s}"))
}

fn git(repo: &Path, args: &[&str]) {
    let status = StdCommand::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git command failed: {args:?}");
}

#[test]
fn status_json_is_single_document() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["--format", "json", "status", "--fast"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert!(v["managed"].is_array());
    assert!(v["unmanaged"].is_array());
}

#[test]
fn manage_list_json_matches_status_shape() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["--format", "json", "manage", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert!(v["managed"].is_array());
    assert!(v["unmanaged"].is_array());
}

#[test]
fn sync_json_is_single_document() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["--format", "json", "sync", "--fast"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    for key in [
        "managed",
        "discovered",
        "links_reconciled",
        "links_created",
        "projects_resynced",
        "files_updated",
        "integrity_issues",
    ] {
        assert!(v.get(key).is_some(), "sync report missing key {key}");
    }
}

#[test]
fn sync_adopt_json_is_single_document() {
    let tmp = tempfile::tempdir().unwrap();
    let skill_dir = tmp.path().join(".claude").join("skills").join("demo-skill");
    fs::create_dir_all(&skill_dir).unwrap();
    fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: demo-skill\ndescription: Demo skill for tests\n---\n\n# Demo\n",
    )
    .unwrap();

    let out = anycontext(tmp.path())
        .args(["--format", "json", "sync", "--fast", "--adopt"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["managed"], 1);
    assert!(
        tmp.path()
            .join(".agents")
            .join("skills")
            .join("demo-skill")
            .join("SKILL.md")
            .exists()
    );
}

#[test]
fn mcp_list_json_includes_store() {
    let tmp = tempfile::tempdir().unwrap();
    let mcp_dir = tmp.path().join(".agents").join("mcp");
    fs::create_dir_all(&mcp_dir).unwrap();
    fs::write(
        mcp_dir.join("test.json"),
        r#"{"command":"echo","args":["hi"]}"#,
    )
    .unwrap();

    let out = anycontext(tmp.path())
        .args(["--format", "json", "mcp", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["store"]["test"]["command"], "echo");
    // `tools` is one record per installed MCP-capable tool, carrying the
    // config path and dialect alongside the servers it holds.
    assert!(v["tools"].is_array());
    assert!(v["store_dir"].as_str().unwrap().ends_with("/.agents/mcp"));
}

#[test]
fn mcp_sync_json_reports_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["--format", "json", "mcp", "sync"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert!(v["synced"].is_number());
    assert!(v["tools"].is_number());
}

#[test]
fn mcp_add_unlink_link_remove_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    // A ~/.claude dir makes claude-code count as installed (MCP config at
    // ~/.claude/settings.json).
    fs::create_dir_all(home.join(".claude").join("skills")).unwrap();
    let settings = home.join(".claude").join("settings.json");
    let store = home.join(".agents").join("mcp").join("srv.json");

    let out = anycontext(home)
        .args(["mcp", "add", "srv", "--command", "echo", "--args", "hi"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(store.exists(), "add must write the canonical store");
    let v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(v["mcpServers"]["srv"]["command"], "echo");

    // Unlink removes the tool entry but keeps the store.
    let out = anycontext(home)
        .args(["mcp", "unlink", "srv", "--tool", "claude-code"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    assert!(v["mcpServers"].get("srv").is_none());
    assert!(store.exists(), "unlink must keep the canonical store");

    // Unlinking an unlinked server fails.
    let out = anycontext(home)
        .args(["mcp", "unlink", "srv"])
        .output()
        .unwrap();
    assert!(!out.status.success());

    // Link re-injects from the store.
    let out = anycontext(home)
        .args(["mcp", "link", "srv"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(v["mcpServers"]["srv"]["command"], "echo");

    // Remove deletes everywhere: tool configs and the store.
    let out = anycontext(home)
        .args(["mcp", "remove", "srv"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!store.exists(), "remove must delete the canonical store");
    let v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    assert!(v["mcpServers"].get("srv").is_none());

    // Removing an unknown server fails.
    let out = anycontext(home)
        .args(["mcp", "remove", "srv"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn sync_leaves_project_mcp_json_project_scoped() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::create_dir_all(home.join(".claude").join("skills")).unwrap();
    let mcp_json = r#"{"mcpServers":{"demo":{"command":"demo-server","args":["--stdio"]}}}"#;
    fs::write(home.join(".mcp.json"), mcp_json).unwrap();

    let out = anycontext(home)
        .args(["--format", "json", "sync", "--fast"])
        .output()
        .unwrap();
    assert!(out.status.success());
    stdout_json(&out.stdout);

    // A project's .mcp.json belongs to that project: sync neither copies it
    // into the global store nor fans it out to user-level tool configs.
    assert!(!home.join(".agents").join("mcp").join("demo.json").exists());
    assert_eq!(
        fs::read_to_string(home.join(".mcp.json")).unwrap(),
        mcp_json
    );
    let settings =
        fs::read_to_string(home.join(".claude").join("settings.json")).unwrap_or_default();
    assert!(!settings.contains("demo-server"), "settings: {settings}");
}

#[test]
fn mcp_adopt_project_promotes_only_named_servers() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::create_dir_all(home.join(".claude").join("skills")).unwrap();
    let proj = home.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(
        proj.join(".mcp.json"),
        r#"{"mcpServers":{"keep":{"command":"keep-server"},"skip":{"command":"skip-server"}}}"#,
    )
    .unwrap();

    let out = anycontext(home)
        .args(["mcp", "adopt", "--project"])
        .arg(&proj)
        .args(["--name", "keep"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let store = home.join(".agents").join("mcp");
    assert!(store.join("keep.json").exists());
    assert!(!store.join("skip.json").exists());
    let settings = fs::read_to_string(home.join(".claude").join("settings.json")).unwrap();
    assert!(settings.contains("keep-server"), "settings: {settings}");
    assert!(!settings.contains("skip-server"), "settings: {settings}");
}

#[test]
fn session_list_json_empty_is_empty_array() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join(".claude").join("projects")).unwrap();

    let out = anycontext(tmp.path())
        .args(["--format", "json", "session", "list", "claude"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v, serde_json::json!([]));
}

#[test]
fn usage_json_splits_cost_effort_and_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = tmp
        .path()
        .join(".claude")
        .join("projects")
        .join("-tmp-proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(
        proj.join("u-1.jsonl"),
        concat!(
            r#"{"type":"user","cwd":"/tmp/proj","timestamp":"2026-01-02T03:04:05Z","message":{"content":"<command-name>/compact</command-name>"}}"#,
            "\n",
            r#"{"type":"assistant","effort":"high","cwd":"/tmp/proj","timestamp":"2026-01-02T03:04:06Z","message":{"id":"msg_1","model":"claude-sonnet-5-5","usage":{"input_tokens":1000000,"output_tokens":100000},"content":[{"type":"tool_use","id":"t1","name":"Skill","input":{"skill":"commit"}},{"type":"tool_use","id":"t2","name":"mcp__slack__post","input":{}}]}}"#,
            "\n",
        ),
    )
    .unwrap();

    let out = anycontext(tmp.path())
        .args(["--format", "json", "usage", "--since", "all"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out.stdout);
    // Sonnet 5.5: $2 in + $10 out per million tokens.
    assert_eq!(v["totals"]["sessions"], 1);
    assert_eq!(v["totals"]["requests"], 1);
    assert!((v["totals"]["cost_usd"].as_f64().unwrap() - 3.0).abs() < 1e-9);
    assert_eq!(v["by_effort"][0]["key"], "high");
    assert_eq!(v["by_model"][0]["key"], "claude-sonnet-5-5");
    assert_eq!(v["skills"][0]["name"], "commit");
    assert_eq!(v["mcp_servers"][0]["name"], "slack");
    assert_eq!(v["commands"][0]["name"], "compact");

    // The default 30-day window leaves the January session out.
    let out = anycontext(tmp.path())
        .args(["--format", "json", "usage"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(stdout_json(&out.stdout)["totals"]["requests"], 0);
}

#[test]
fn session_list_and_export_json() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = tmp
        .path()
        .join(".claude")
        .join("projects")
        .join("-tmp-proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(
        proj.join("abc-123.jsonl"),
        concat!(
            r#"{"type":"user","cwd":"/tmp/proj","timestamp":"2026-01-02T03:04:05Z","message":{"content":"hello anycontext"}}"#,
            "\n",
            r#"{"type":"assistant","timestamp":"2026-01-02T03:04:06Z","message":{"content":[{"type":"text","text":"hi there"}]}}"#,
            "\n",
        ),
    )
    .unwrap();

    let out = anycontext(tmp.path())
        .args(["--format", "json", "session", "list", "claude"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    let sessions = v.as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["id"], "abc-123");
    assert_eq!(sessions[0]["first_prompt"], "hello anycontext");
    assert_eq!(sessions[0]["cwd"], "/tmp/proj");

    let out = anycontext(tmp.path())
        .args(["--format", "json", "session", "export", "claude", "--last"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["id"], "abc-123");
    assert_eq!(v["source"], "claude");
    assert!(v["markdown"].as_str().unwrap().contains("hello anycontext"));
}

#[test]
fn session_sync_brief_context_stages_allowed_handoff_only() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = tmp
        .path()
        .join(".claude")
        .join("projects")
        .join("-tmp-proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(
        proj.join("abc-123.jsonl"),
        concat!(
            r#"{"type":"system","timestamp":"2026-01-02T03:04:04Z","message":{"content":"hidden system prompt"}}"#,
            "\n",
            r#"{"type":"user","cwd":"/tmp/proj","timestamp":"2026-01-02T03:04:05Z","message":{"content":"continue the refactor"}}"#,
            "\n",
            r#"{"type":"assistant","timestamp":"2026-01-02T03:04:06Z","message":{"content":[{"type":"text","text":"I will inspect the files"},{"type":"tool_use","name":"Bash","input":{"command":"cat secret.txt"}}]}}"#,
            "\n",
        ),
    )
    .unwrap();

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "session",
            "sync",
            "claude",
            "codex",
            "--last",
            "--context",
            "brief",
            "--note",
            "Use this as background only.",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out.stdout);
    assert_eq!(v["source"], "claude-code");
    assert_eq!(v["target"], "codex");
    assert_eq!(v["session_id"], "abc-123");
    assert!(Path::new(v["archive"].as_str().unwrap()).is_file());
    assert_eq!(v["context"], "brief");

    let path = v["path"].as_str().unwrap();
    let handoff = fs::read_to_string(path).unwrap();
    assert!(handoff.contains("Context policy: brief"));
    assert!(handoff.contains("Use this as background only."));
    assert!(handoff.contains("continue the refactor"));
    assert!(handoff.contains("I will inspect the files"));
    assert!(!handoff.contains("hidden system prompt"));
    assert!(!handoff.contains("cat secret.txt"));
}

#[test]
fn session_policy_json_describes_allowed_context() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["--format", "json", "session", "policy"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);

    assert_eq!(v["default_context"], "brief");
    let modes = v["modes"].as_array().unwrap();
    let brief = modes.iter().find(|mode| mode["name"] == "brief").unwrap();
    assert_eq!(brief["default"], true);
    assert_eq!(brief["requires_explicit_selection"], false);
    assert!(brief["includes"].to_string().contains("user text"));
    assert!(brief["excludes"].to_string().contains("system prompts"));
    assert!(brief["excludes"].to_string().contains("tool results"));

    let full = modes.iter().find(|mode| mode["name"] == "full").unwrap();
    assert_eq!(full["requires_explicit_selection"], true);
    assert!(v["safeguards"].to_string().contains("--dry-run"));
}

#[test]
#[cfg(unix)]
fn fleet_survey_and_list_json_parse_helper_output() {
    let tmp = tempfile::tempdir().unwrap();
    let helper = tmp.path().join("fleet.sh");
    fs::write(
        &helper,
        r#"#!/bin/sh
case "$1" in
  survey)
    printf 'SESSION\tWINDOW\tPANE\tCOMMAND\tAGENT\tROLE\tNAME\tCWD\n'
    printf 'main\tapi\t%%7\tcodex\tyes\tagent\treviewer\t/tmp/repo\n'
    ;;
  list)
    printf 'WINDOW\tNAME\tTOOL\tSTATE\tPANE\n'
    printf 'api\treviewer\tcodex\tneeds-permission\t%%7\n'
    ;;
  doctor)
    printf 'tmux=ok\n'
    ;;
  start)
    printf 'FLEET=%s\nATTACH=tmux attach -t %s\n' "$2" "$2"
    ;;
  *)
    printf 'unknown command\n' >&2
    exit 2
    ;;
esac
"#,
    )
    .unwrap();
    let mut perms = fs::metadata(&helper).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&helper, perms).unwrap();

    let out = anycontext(tmp.path())
        .env("ANYCONTEXT_FLEET_SH", &helper)
        .args(["--format", "json", "fleet", "--backend", "tmux", "survey"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v[0]["session"], "main");
    assert_eq!(v[0]["pane"], "%7");
    assert_eq!(v[0]["agent"], true);
    assert_eq!(v[0]["role"], "agent");

    let out = anycontext(tmp.path())
        .env("ANYCONTEXT_FLEET_SH", &helper)
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "tmux",
            "list",
            "main",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v[0]["state"], "needs-permission");

    let out = anycontext(tmp.path())
        .env("ANYCONTEXT_FLEET_SH", &helper)
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "tmux",
            "start",
            "main",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["FLEET"], "main");
}

#[test]
fn fleet_store_backend_works_without_tmux() {
    let tmp = tempfile::tempdir().unwrap();

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "start",
            "main",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["backend"], "store");
    assert_eq!(v["FLEET"], "main");

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "spawn",
            "main",
            "api",
            "codex",
            "--name",
            "reviewer",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    let pane = v["PANE"].as_str().unwrap().to_string();
    assert!(pane.starts_with("store:main:reviewer"));

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "send",
            &pane,
            "review",
            "the",
            "diff",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "capture",
            &pane,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert!(v["capture"].as_str().unwrap().contains("review the diff"));

    let guardian_line =
        format!(r#"GUARDIAN[{pane}]: needs-permission - "Approve edit?" - awaiting user decision"#);
    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "event",
            "main",
            &guardian_line,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["backend"], "store");
    assert_eq!(v["pane"], pane);
    assert_eq!(v["state"], "needs-permission");
    assert_eq!(v["summary"], r#""Approve edit?""#);

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "list",
            "main",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v[0]["state"], "needs-permission");

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "capture",
            &pane,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert!(v["capture"].as_str().unwrap().contains(&guardian_line));

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "mark",
            "main",
            &pane,
            "done",
            "--note",
            "Review completed.",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["state"], "done");

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "list",
            "main",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v[0]["state"], "done");

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "capture",
            &pane,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert!(v["capture"].as_str().unwrap().contains("Review completed."));

    let out = anycontext(tmp.path())
        .args(["--format", "json", "fleet", "--backend", "store", "survey"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v[0]["session"], "main");
    assert_eq!(v[0]["role"], "agent");

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "attach",
            "main",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["backend"], "store");
    assert_eq!(v["fleet"], "main");
    assert_eq!(v["command"], "anycontext fleet --backend store list main");
}

#[test]
fn fleet_spawn_can_create_managed_worktree_for_agent_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();

    let status = StdCommand::new("git")
        .arg("init")
        .arg(&repo)
        .status()
        .unwrap();
    assert!(status.success());
    git(&repo, &["config", "user.email", "anycontext@example.com"]);
    git(&repo, &["config", "user.name", "anycontext"]);
    fs::write(repo.join("README.md"), "# demo\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-m", "initial"]);

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "spawn",
            "work",
            "api",
            "codex",
            "--name",
            "api-agent",
            "--worktree",
            "api",
            "--repo",
            repo.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(repo.join(".worktrees").join("api").exists());

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "survey",
            "work",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    let actual = fs::canonicalize(v[0]["cwd"].as_str().unwrap()).unwrap();
    let expected = fs::canonicalize(repo.join(".worktrees").join("api")).unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn session_route_brief_context_to_store_fleet_excludes_tool_output() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();

    let proj = home.join(".claude").join("projects").join("-tmp-proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(
        proj.join("abc-123.jsonl"),
        concat!(
            r#"{"type":"system","timestamp":"2026-01-02T03:04:04Z","message":{"content":"hidden system prompt"}}"#,
            "\n",
            r#"{"type":"user","cwd":"/tmp/proj","timestamp":"2026-01-02T03:04:05Z","message":{"content":"continue the refactor"}}"#,
            "\n",
            r#"{"type":"assistant","timestamp":"2026-01-02T03:04:06Z","message":{"content":[{"type":"text","text":"I will inspect the files"},{"type":"tool_use","name":"Bash","input":{"command":"cat secret.txt"}}]}}"#,
            "\n",
        ),
    )
    .unwrap();

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "start",
            "handoff",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "spawn",
            "handoff",
            "api",
            "codex",
            "--name",
            "receiver",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let pane = stdout_json(&out.stdout)["PANE"]
        .as_str()
        .unwrap()
        .to_string();

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "session",
            "route",
            "claude",
            &pane,
            "--last",
            "--backend",
            "store",
            "--note",
            "Use this as background only.",
            "--dry-run",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out.stdout);
    let preview = v["markdown"].as_str().unwrap();
    assert_eq!(v["dry_run"], true);
    assert_eq!(v["context"], "brief");
    assert!(preview.contains("continue the refactor"));
    assert!(preview.contains("I will inspect the files"));
    assert!(!preview.contains("hidden system prompt"));
    assert!(!preview.contains("cat secret.txt"));

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "capture",
            &pane,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let capture = stdout_json(&out.stdout)["capture"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!capture.contains("continue the refactor"));

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "session",
            "route",
            "claude",
            &pane,
            "--last",
            "--backend",
            "store",
            "--note",
            "Use this as background only.",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out.stdout);
    assert_eq!(v["context"], "brief");
    assert_eq!(v["pane"], pane);

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "capture",
            &pane,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let capture = stdout_json(&out.stdout)["capture"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(capture.contains("continue the refactor"));
    assert!(capture.contains("I will inspect the files"));
    assert!(capture.contains("Use this as background only."));
    assert!(!capture.contains("hidden system prompt"));
    assert!(!capture.contains("cat secret.txt"));
}

#[test]
fn session_active_and_route_active_match_store_pane_by_tool_and_cwd() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();

    let proj = home.join(".claude").join("projects").join("-tmp-proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(
        proj.join("abc-123.jsonl"),
        concat!(
            r#"{"type":"user","cwd":"/tmp/proj","timestamp":"2026-01-02T03:04:05Z","message":{"content":"resume the active task"}}"#,
            "\n",
            r#"{"type":"assistant","timestamp":"2026-01-02T03:04:06Z","message":{"content":[{"type":"text","text":"active task noted"}]}}"#,
            "\n",
        ),
    )
    .unwrap();

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "spawn",
            "active",
            "api",
            "claude",
            "--name",
            "receiver",
            "--dir",
            "/tmp/proj",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let pane = stdout_json(&out.stdout)["PANE"]
        .as_str()
        .unwrap()
        .to_string();

    let out = anycontext(home)
        .args(["--format", "json", "session", "active", "--pane", &pane])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out.stdout);
    assert_eq!(v[0]["pane"], pane);
    assert_eq!(v[0]["session"]["id"], "abc-123");
    assert_eq!(v[0]["session"]["reason"], "tool,cwd-exact");

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "session",
            "route-active",
            &pane,
            "--backend",
            "store",
            "--note",
            "Auto-routed context.",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out.stdout);
    assert_eq!(v["session_id"], "abc-123");
    assert_eq!(v["matched"]["reason"], "tool,cwd-exact");

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "capture",
            &pane,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let capture = stdout_json(&out.stdout)["capture"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(capture.contains("resume the active task"));
    assert!(capture.contains("Auto-routed context."));
}

#[test]
fn session_route_fleet_routes_each_matched_active_pane() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();

    let proj_a = home.join(".claude").join("projects").join("-tmp-proj-a");
    let proj_b = home.join(".claude").join("projects").join("-tmp-proj-b");
    fs::create_dir_all(&proj_a).unwrap();
    fs::create_dir_all(&proj_b).unwrap();
    fs::write(
        proj_a.join("aaa-111.jsonl"),
        concat!(
            r#"{"type":"user","cwd":"/tmp/proj-a","timestamp":"2026-01-02T03:04:05Z","message":{"content":"continue API work"}}"#,
            "\n",
            r#"{"type":"assistant","timestamp":"2026-01-02T03:04:06Z","message":{"content":[{"type":"text","text":"API context ready"}]}}"#,
            "\n",
        ),
    )
    .unwrap();
    fs::write(
        proj_b.join("bbb-222.jsonl"),
        concat!(
            r#"{"type":"user","cwd":"/tmp/proj-b","timestamp":"2026-01-02T03:05:05Z","message":{"content":"continue UI work"}}"#,
            "\n",
            r#"{"type":"assistant","timestamp":"2026-01-02T03:05:06Z","message":{"content":[{"type":"text","text":"UI context ready"}]}}"#,
            "\n",
        ),
    )
    .unwrap();

    let mut panes = Vec::new();
    for (name, dir) in [
        ("api", "/tmp/proj-a"),
        ("ui", "/tmp/proj-b"),
        ("unmatched", "/tmp/no-session"),
    ] {
        let out = anycontext(home)
            .args([
                "--format",
                "json",
                "fleet",
                "--backend",
                "store",
                "spawn",
                "bulk",
                "work",
                "claude",
                "--name",
                name,
                "--dir",
                dir,
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        panes.push(
            stdout_json(&out.stdout)["PANE"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "session",
            "route-fleet",
            "bulk",
            "--dry-run",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out.stdout);
    assert_eq!(v["dry_run"], true);
    assert_eq!(v["routed"].as_array().unwrap().len(), 2);
    assert_eq!(v["skipped"].as_array().unwrap().len(), 1);
    assert!(v["routed"].to_string().contains("continue API work"));
    assert!(v["routed"].to_string().contains("continue UI work"));

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "session",
            "route-fleet",
            "bulk",
            "--note",
            "Bulk route context.",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out.stdout);
    assert_eq!(v["dry_run"], false);
    assert_eq!(v["routed"].as_array().unwrap().len(), 2);
    assert_eq!(v["skipped"].as_array().unwrap().len(), 1);

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "capture",
            &panes[0],
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let capture = stdout_json(&out.stdout)["capture"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(capture.contains("continue API work"));
    assert!(capture.contains("Bulk route context."));

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "fleet",
            "--backend",
            "store",
            "capture",
            &panes[1],
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let capture = stdout_json(&out.stdout)["capture"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(capture.contains("continue UI work"));
    assert!(capture.contains("Bulk route context."));
}

#[test]
fn worktree_create_list_remove_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();

    let status = StdCommand::new("git")
        .arg("init")
        .arg(&repo)
        .status()
        .unwrap();
    assert!(status.success());
    git(&repo, &["config", "user.email", "anycontext@example.com"]);
    git(&repo, &["config", "user.name", "anycontext"]);
    fs::write(repo.join("README.md"), "# demo\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-m", "initial"]);

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "worktree",
            "create",
            "api",
            "--repo",
            repo.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out.stdout);
    assert_eq!(v["branch"], "worktree-api");
    assert!(repo.join(".worktrees").join("api").exists());
    assert!(
        fs::read_to_string(repo.join(".git").join("info").join("exclude"))
            .unwrap()
            .contains(".worktrees/")
    );

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "worktree",
            "list",
            repo.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    let entries = v.as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .any(|entry| entry["branch"] == "worktree-api")
    );

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "worktree",
            "remove",
            "api",
            "--repo",
            repo.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out.stdout);
    assert_eq!(v["branch"], "worktree-api");
    assert_eq!(v["branch_deleted"], true);
    assert!(!repo.join(".worktrees").join("api").exists());
}

#[test]
fn validate_json_reports_validity() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("demo-skill");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        "---\nname: demo-skill\ndescription: Demo skill for tests\n---\n\n# Demo\n",
    )
    .unwrap();

    let out = anycontext(tmp.path())
        .args([
            "--format",
            "json",
            "manage",
            "validate",
            dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["valid"], true);
    assert_eq!(v["name"], "demo-skill");
    assert!(v["issues"].as_array().unwrap().is_empty());
}

#[test]
fn prune_json_defaults_to_dry_run() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["--format", "json", "prune"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["dry_run"], true);
    assert_eq!(v["total"], 0);
}

#[test]
fn project_status_json_shape() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["--format", "json", "project", "status"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert!(v["synced"].is_array());
    assert!(v["desynced"].is_array());
    assert!(v["discovered"].is_array());
}

#[test]
fn verify_json_clean_store_exits_zero() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["--format", "json", "manage", "verify"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v, serde_json::json!([]));
}

#[test]
fn project_sync_same_basename_does_not_collide() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let work = home.join("work").join("app");
    let personal = home.join("personal").join("app");
    for dir in [&work, &personal] {
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join("AGENTS.md"), format!("# {}\n", dir.display())).unwrap();
    }

    for dir in [&work, &personal] {
        let out = anycontext(home)
            .args(["--format", "json", "project", "sync", dir.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(out.status.success());
        let v = stdout_json(&out.stdout);
        assert_eq!(v["path"], dir.to_str().unwrap());
    }

    // Both projects must be tracked side by side, not overwrite each other.
    let out = anycontext(home)
        .args(["--format", "json", "project", "status"])
        .output()
        .unwrap();
    let v = stdout_json(&out.stdout);
    assert_eq!(v["synced"].as_array().unwrap().len(), 2);

    // Each store dir keeps its own AGENTS.md content.
    let store = home.join(".agents").join("projects");
    let mut contents: Vec<String> = fs::read_dir(&store)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| fs::read_to_string(e.path().join("AGENTS.md")).unwrap())
        .collect();
    contents.sort();
    assert_eq!(contents.len(), 2);
    assert_ne!(contents[0], contents[1]);

    // A bare ambiguous basename is rejected instead of guessing.
    let out = anycontext(home)
        .args(["project", "desync", "app"])
        .output()
        .unwrap();
    assert!(!out.status.success());

    // A full path still resolves.
    let out = anycontext(home)
        .args(["project", "desync", work.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn adopt_copies_to_store_and_never_touches_the_original() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let skill_dir = home.join(".claude").join("skills").join("demo-skill");
    fs::create_dir_all(&skill_dir).unwrap();
    let skill_md = "---\nname: demo-skill\ndescription: Demo skill for tests\n---\n\n# Demo\n";
    fs::write(skill_dir.join("SKILL.md"), skill_md).unwrap();

    let out = anycontext(home)
        .args(["--format", "json", "sync", "--fast", "--adopt"])
        .output()
        .unwrap();
    assert!(out.status.success());

    // The original stays a real directory with its content intact — adoption
    // copies to the store, it never leaves a symlink behind in the source.
    let original = home.join(".claude").join("skills").join("demo-skill");
    let meta = fs::symlink_metadata(&original).unwrap();
    assert!(
        meta.file_type().is_dir(),
        "original must remain a real directory"
    );
    assert_eq!(
        fs::read_to_string(original.join("SKILL.md")).unwrap(),
        skill_md
    );
    assert!(
        home.join(".agents")
            .join("skills")
            .join("demo-skill")
            .join("SKILL.md")
            .exists()
    );

    // The original is recorded as the resource's local source of truth.
    let out = anycontext(home)
        .args(["--format", "json", "manage", "list"])
        .output()
        .unwrap();
    let v = stdout_json(&out.stdout);
    let managed = v["managed"].as_array().unwrap();
    assert_eq!(managed.len(), 1);
    assert_eq!(managed[0]["source_type"], "local");
    assert_eq!(managed[0]["source"], original.to_str().unwrap());

    // Deleting the store copy leaves a dead config entry; prune --yes removes
    // it without touching the original.
    fs::remove_dir_all(home.join(".agents").join("skills").join("demo-skill")).unwrap();
    let out = anycontext(home)
        .args(["--format", "json", "prune", "--yes"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["dry_run"], false);
    assert_eq!(v["broken_resources"].as_array().unwrap().len(), 1);
    assert!(
        original.join("SKILL.md").exists(),
        "prune must never delete the original"
    );

    // Store and config are consistent again.
    let out = anycontext(home)
        .args(["--format", "json", "manage", "verify"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(stdout_json(&out.stdout), serde_json::json!([]));

    let out = anycontext(home)
        .args(["--format", "json", "manage", "list"])
        .output()
        .unwrap();
    let v = stdout_json(&out.stdout);
    assert!(v["managed"].as_array().unwrap().is_empty());
}

#[test]
fn unlink_then_link_round_trips_the_tool_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let skill_dir = home.join(".claude").join("skills").join("linked-skill");
    fs::create_dir_all(&skill_dir).unwrap();
    fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: linked-skill\ndescription: Linked skill for tests\n---\n\n# Linked\n",
    )
    .unwrap();

    let out = anycontext(home)
        .args(["--format", "json", "sync", "--fast", "--adopt"])
        .output()
        .unwrap();
    assert!(out.status.success());

    // The tool-dir original is reconciled as a copy-strategy link.
    let link = home.join(".claude").join("skills").join("linked-skill");
    assert!(fs::symlink_metadata(&link).unwrap().file_type().is_dir());

    let out = anycontext(home)
        .args(["manage", "unlink", "linked-skill", "claude-code"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        fs::symlink_metadata(&link).is_err(),
        "unlink must remove the copied directory"
    );

    let out = anycontext(home)
        .args(["manage", "link", "linked-skill", "claude-code"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        fs::symlink_metadata(&link).unwrap().file_type().is_dir(),
        "relink must create a real copy by default"
    );
    assert!(
        link.join("SKILL.md").exists(),
        "relinked copy must contain the skill"
    );

    // Symlink linking stays available as an explicit opt-in.
    let out = anycontext(home)
        .args(["manage", "unlink", "linked-skill", "claude-code"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let out = anycontext(home)
        .args(["manage", "link", "linked-skill", "claude-code", "--symlink"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "--symlink must create a symlink"
    );
    assert!(
        link.join("SKILL.md").exists(),
        "symlink must resolve into the store"
    );
}

#[test]
fn dedup_reports_identical_content_found_in_two_locations() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let content = "---\nname: twin\ndescription: Same content in two skills\n---\n\n# Twin\n";
    for name in ["twin-a", "twin-b"] {
        let dir = home.join(".claude").join("skills").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), content).unwrap();
    }

    // Populate the discovery cache.
    let out = anycontext(home)
        .args(["--format", "json", "status", "--fast"])
        .output()
        .unwrap();
    assert!(out.status.success());

    let out = anycontext(home)
        .args(["--format", "json", "manage", "list", "--by-hash"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    let groups = v["by_hash"].as_array().unwrap();
    assert_eq!(groups.len(), 1, "expected one duplicate group: {v}");
    assert_eq!(groups[0]["members"].as_array().unwrap().len(), 2);
}

// ---------------------------------------------------------------------------
// Discovery: bootstrap, tools, commands
// ---------------------------------------------------------------------------

#[test]
fn bootstrap_installs_bundled_skills_and_links_them_into_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::create_dir_all(home.join(".claude")).unwrap();

    let out = anycontext(home)
        .args(["--format", "json", "bootstrap"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);

    let names: Vec<&str> = v["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"anycontext"), "got {names:?}");
    assert!(names.contains(&"recall-history"), "got {names:?}");
    let recall = include_str!("../skills/recall-history/SKILL.md");
    for base in [".agents", ".claude"] {
        assert_eq!(
            fs::read_to_string(home.join(base).join("skills/recall-history/SKILL.md")).unwrap(),
            recall
        );
    }
    assert_eq!(v["skills"][0]["status"], "installed");
    assert!(
        v["skills"][0]["linked"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "claude-code")
    );

    // Store copy and tool copy both land on disk.
    assert!(home.join(".agents/skills/anycontext/SKILL.md").exists());
    assert!(home.join(".claude/skills/anycontext/SKILL.md").exists());

    // Re-running is idempotent, not a duplicate install.
    let again = anycontext(home)
        .args(["--format", "json", "bootstrap"])
        .output()
        .unwrap();
    assert!(again.status.success());
    let v2 = stdout_json(&again.stdout);
    assert_eq!(v2["skills"][0]["status"], "unchanged");
}

#[test]
fn bootstrap_keeps_a_same_named_skill_the_user_owns() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let mine = home.join(".agents/skills/anycontext");
    fs::create_dir_all(&mine).unwrap();
    fs::write(mine.join("SKILL.md"), "mine, hands off").unwrap();

    let out = anycontext(home)
        .args(["--format", "json", "bootstrap"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    let usage = v["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "anycontext")
        .unwrap();
    assert_eq!(usage["status"], "skipped");
    assert_eq!(
        fs::read_to_string(mine.join("SKILL.md")).unwrap(),
        "mine, hands off"
    );
}

/// The platform config folder `dirs::config_dir()` resolves to under `home`.
fn config_base(home: &Path) -> std::path::PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        home.join(".config")
    }
}

/// Install with the current binary, then rewrite the result so it looks like
/// an agentspec install: the old config folder, owner tag and skill name.
/// Returns the old and new config folders.
fn make_pre_rename_install(home: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    fs::create_dir_all(home.join(".claude")).unwrap();
    anycontext(home)
        .args(["--format", "json", "bootstrap"])
        .assert()
        .success();
    let (old_cfg, new_cfg) = (
        config_base(home).join("agentspec"),
        config_base(home).join("anycontext"),
    );
    fs::rename(&new_cfg, &old_cfg).unwrap();
    let yml = old_cfg.join("config.yml");
    let legacy = fs::read_to_string(&yml)
        .unwrap()
        .replace("bundled:anycontext", "bundled:agentspec")
        .replace("skills/anycontext", "skills/agentspec-usage")
        .replace("name: anycontext", "name: agentspec-usage");
    fs::write(&yml, legacy).unwrap();
    for dir in [".agents/skills", ".claude/skills"] {
        fs::rename(
            home.join(dir).join("anycontext"),
            home.join(dir).join("agentspec-usage"),
        )
        .unwrap();
    }
    (old_cfg, new_cfg)
}

#[test]
fn bootstrap_migrates_state_from_before_the_rename() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (old_cfg, new_cfg) = make_pre_rename_install(home);

    let out = anycontext(home)
        .args(["--format", "json", "bootstrap"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!old_cfg.exists() && new_cfg.join("config.yml").exists());
    let cfg = fs::read_to_string(new_cfg.join("config.yml")).unwrap();
    assert!(!cfg.contains("agentspec"), "{cfg}");
    for dir in [".agents/skills", ".claude/skills"] {
        assert!(!home.join(dir).join("agentspec-usage").exists(), "{dir}");
        let skill = fs::read_to_string(home.join(dir).join("anycontext/SKILL.md")).unwrap();
        assert!(skill.contains("## /anycontext migrate"), "{dir}");
        assert!(skill.contains("anycontext session resume"), "{dir}");
    }
}

#[test]
fn sync_retires_an_edited_pre_rename_skill_into_backups() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (_, new_cfg) = make_pre_rename_install(home);
    let skill = home.join(".agents/skills/agentspec-usage/SKILL.md");
    let edited = format!("{}\nmy notes\n", fs::read_to_string(&skill).unwrap());
    fs::write(&skill, &edited).unwrap();

    anycontext(home)
        .args(["--format", "json", "sync", "--fast"])
        .assert()
        .success();
    assert!(!home.join(".agents/skills/agentspec-usage").exists());
    let saved: Vec<_> = fs::read_dir(new_cfg.join("backups"))
        .unwrap()
        .map(|e| e.unwrap().path().join("agentspec-usage/SKILL.md"))
        .filter(|p| p.exists())
        .collect();
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert_eq!(fs::read_to_string(&saved[0]).unwrap(), edited);
}

#[test]
fn bootstrap_keeps_a_user_owned_skill_with_the_retired_name() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let mine = home.join(".agents/skills/agentspec-usage");
    fs::create_dir_all(&mine).unwrap();
    fs::write(mine.join("SKILL.md"), "mine").unwrap();
    anycontext(home)
        .args(["--format", "json", "bootstrap"])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(mine.join("SKILL.md")).unwrap(), "mine");
}

#[test]
fn permissions_sync_adopts_the_pre_rename_sentinel() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::create_dir_all(home.join(".agents")).unwrap();
    fs::write(
        home.join(".agents/permissions.yml"),
        "allow:\n  - kind: shell\n    cmd: ls\ndeny: []\n",
    )
    .unwrap();
    fs::create_dir_all(home.join(".claude")).unwrap();
    let settings = home.join(".claude/settings.json");
    fs::write(
        &settings,
        r#"{"permissions":{"allow":["Bash(rm)","Bash(mine)"],"__agentspec_managed":["Bash(rm)"]}}"#,
    )
    .unwrap();

    anycontext(home)
        .args(["permissions", "sync", "--tool", "claude-code"])
        .assert()
        .success();
    let v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(
        v["permissions"]["allow"],
        serde_json::json!(["Bash(mine)", "Bash(ls)"])
    );
    assert_eq!(
        v["permissions"]["__anycontext_managed"],
        serde_json::json!(["Bash(ls)"])
    );
    assert!(v["permissions"].get("__agentspec_managed").is_none());
}

#[test]
fn tools_json_reports_every_supported_tool() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["--format", "json", "tools"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    let tools = v["tools"].as_array().unwrap();
    assert_eq!(tools.len(), v["total"].as_u64().unwrap() as usize);
    let copilot = tools
        .iter()
        .find(|t| t["slug"] == "github-copilot")
        .expect("github-copilot must be listed");
    assert_eq!(copilot["mcp"]["dialect"], "json");
}

#[test]
fn commands_json_exposes_the_full_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["--format", "json", "commands"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["name"], "anycontext");
    assert!(v["long_about"].as_str().unwrap().contains("~/.agents/"));
    let mcp = v["subcommands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "mcp")
        .unwrap();
    let subs: Vec<&str> = mcp["subcommands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(subs.contains(&"doctor"), "got {subs:?}");
    assert!(subs.contains(&"adopt"), "got {subs:?}");
}

// ---------------------------------------------------------------------------
// MCP parity across tool dialects
// ---------------------------------------------------------------------------

/// Make the tools with distinct MCP dialects look installed.
fn install_mcp_tools(home: &Path) {
    for dir in [
        ".claude",
        ".copilot",
        ".cursor",
        ".codex",
        ".config/opencode",
    ] {
        fs::create_dir_all(home.join(dir)).unwrap();
    }
    // A hand-written Codex config the write must not clobber.
    fs::write(
        home.join(".codex/config.toml"),
        "# hand written\nmodel = \"gpt\"\n",
    )
    .unwrap();
}

#[test]
fn mcp_add_writes_each_tool_in_its_own_dialect() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    install_mcp_tools(home);

    let out = anycontext(home)
        .args([
            "mcp",
            "add",
            "sr",
            "--command",
            "sr",
            "--args",
            "mcp serve",
            "--env",
            "API_KEY=secret",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // GitHub Copilot: mcpServers JSON at its own config path.
    let copilot: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(home.join(".copilot/mcp-config.json")).unwrap())
            .unwrap();
    assert_eq!(copilot["mcpServers"]["sr"]["command"], "sr");
    assert_eq!(copilot["mcpServers"]["sr"]["env"]["API_KEY"], "secret");

    // Codex: TOML tables, with the user's existing config preserved.
    let codex = fs::read_to_string(home.join(".codex/config.toml")).unwrap();
    assert!(codex.contains("# hand written"), "comment lost:\n{codex}");
    assert!(codex.contains("[mcp_servers.sr]"), "no table:\n{codex}");
    assert!(codex.contains("command = \"sr\""), "{codex}");

    // OpenCode: argv array under `mcp`.
    let oc: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(home.join(".config/opencode/opencode.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(oc["mcp"]["sr"]["type"], "local");
    assert_eq!(
        oc["mcp"]["sr"]["command"],
        serde_json::json!(["sr", "mcp", "serve"])
    );
}

#[test]
fn mcp_remove_clears_every_dialect() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    install_mcp_tools(home);

    anycontext(home)
        .args(["mcp", "add", "sr", "--command", "sr"])
        .output()
        .unwrap();
    let out = anycontext(home)
        .args(["mcp", "remove", "sr"])
        .output()
        .unwrap();
    assert!(out.status.success());

    let codex = fs::read_to_string(home.join(".codex/config.toml")).unwrap();
    assert!(!codex.contains("mcp_servers.sr"), "{codex}");
    let oc: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(home.join(".config/opencode/opencode.json")).unwrap(),
    )
    .unwrap();
    assert!(oc["mcp"].get("sr").is_none());
    assert!(!home.join(".agents/mcp/sr.json").exists());
}

#[test]
fn mcp_adopt_pulls_tool_native_servers_into_the_store() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    install_mcp_tools(home);
    // A server registered directly in Copilot, never through anycontext.
    fs::write(
        home.join(".copilot/mcp-config.json"),
        r#"{"mcpServers":{"native":{"command":"foo","args":["bar"]}}}"#,
    )
    .unwrap();

    let out = anycontext(home)
        .args(["--format", "json", "mcp", "adopt"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["adopted"], serde_json::json!(["native"]));

    let stored: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(home.join(".agents/mcp/native.json")).unwrap())
            .unwrap();
    assert_eq!(stored["command"], "foo");

    // The original tool config is untouched by adoption.
    let copilot: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(home.join(".copilot/mcp-config.json")).unwrap())
            .unwrap();
    assert_eq!(copilot["mcpServers"]["native"]["command"], "foo");
}

#[test]
fn mcp_doctor_json_reports_dialect_and_install_state() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::create_dir_all(home.join(".copilot")).unwrap();

    let out = anycontext(home)
        .args(["--format", "json", "mcp", "doctor"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    let rows = v["tools"].as_array().unwrap();
    let copilot = rows.iter().find(|r| r["tool"] == "github-copilot").unwrap();
    assert_eq!(copilot["installed"], true);
    assert_eq!(copilot["dialect"], "json");
    assert!(
        copilot["path"]
            .as_str()
            .unwrap()
            .ends_with(".copilot/mcp-config.json")
    );
    let codex = rows.iter().find(|r| r["tool"] == "codex").unwrap();
    assert_eq!(codex["installed"], false);
    assert_eq!(codex["dialect"], "toml");
}

#[test]
fn mcp_list_json_flags_servers_missing_from_the_store() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::create_dir_all(home.join(".copilot")).unwrap();
    fs::write(
        home.join(".copilot/mcp-config.json"),
        r#"{"mcpServers":{"native":{"command":"foo"}}}"#,
    )
    .unwrap();

    let out = anycontext(home)
        .args(["--format", "json", "mcp", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    let copilot = v["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["tool"] == "github-copilot")
        .unwrap();
    assert_eq!(copilot["unadopted"], serde_json::json!(["native"]));
}

// ---------------------------------------------------------------------------
// Session search
// ---------------------------------------------------------------------------

/// Write a minimal Claude Code transcript with a user and an assistant turn.
fn write_claude_session(home: &Path, project_dir: &str, id: &str, user: &str, assistant: &str) {
    let dir = home.join(".claude/projects").join(project_dir);
    fs::create_dir_all(&dir).unwrap();
    let lines = format!(
        r#"{{"type":"user","sessionId":"{id}","cwd":"/tmp/proj","timestamp":"2026-01-02T03:04:05Z","message":{{"role":"user","content":"{user}"}}}}
{{"type":"assistant","sessionId":"{id}","cwd":"/tmp/proj","timestamp":"2026-01-02T03:05:05Z","message":{{"role":"assistant","content":[{{"type":"text","text":"{assistant}"}}]}}}}
"#
    );
    fs::write(dir.join(format!("{id}.jsonl")), lines).unwrap();
}

#[test]
fn session_search_json_is_single_document_when_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["--format", "json", "session", "search", "anything"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["matched"], 0);
    assert!(v["results"].as_array().unwrap().is_empty());
    assert!(!tmp.path().join(".agents").exists());
}

#[test]
fn session_search_role_filter_excludes_assistant_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    write_claude_session(
        home,
        "-tmp-proj",
        "sess-user",
        "please add rate limiting",
        "sure thing",
    );
    write_claude_session(
        home,
        "-tmp-proj",
        "sess-asst",
        "unrelated question",
        "adding rate limiting now",
    );

    // Both sessions mention the phrase somewhere.
    let all = anycontext(home)
        .args(["--format", "json", "session", "search", "rate limiting"])
        .output()
        .unwrap();
    let v = stdout_json(&all.stdout);
    assert_eq!(v["matched"], 2, "{}", String::from_utf8_lossy(&all.stdout));

    // Only one has it in a user message.
    let user_only = anycontext(home)
        .args([
            "--format",
            "json",
            "session",
            "search",
            "rate limiting",
            "--role",
            "user",
        ])
        .output()
        .unwrap();
    let v = stdout_json(&user_only.stdout);
    assert_eq!(v["matched"], 1);
    assert_eq!(v["results"][0]["id"], "sess-user");
    assert_eq!(v["results"][0]["matches"][0]["role"], "user");
    assert_eq!(
        v["results"][0]["export_command"],
        "anycontext session export claude sess-user"
    );
}

#[test]
fn session_search_limit_and_project_filters_apply() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    for i in 0..5 {
        write_claude_session(home, "-tmp-proj", &format!("s{i}"), "shared token", "ok");
    }

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "session",
            "search",
            "shared token",
            "--limit",
            "2",
        ])
        .output()
        .unwrap();
    let v = stdout_json(&out.stdout);
    assert_eq!(v["results"].as_array().unwrap().len(), 2);
    assert_eq!(v["truncated"], true);

    let miss = anycontext(home)
        .args([
            "--format",
            "json",
            "session",
            "search",
            "shared token",
            "--project",
            "no-such-project",
        ])
        .output()
        .unwrap();
    assert_eq!(stdout_json(&miss.stdout)["matched"], 0);
}

#[test]
fn session_search_rejects_an_unknown_role() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["session", "search", "x", "--role", "wizard"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown role"));
}

#[test]
fn session_list_without_a_source_merges_every_tool() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    write_claude_session(home, "-tmp-proj", "abc-123", "hello anycontext", "hi");

    let out = anycontext(home)
        .args(["--format", "json", "session", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    let sessions = v.as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["id"], "abc-123");
    assert_eq!(sessions[0]["tool_slug"], "claude-code");
}

#[test]
fn session_search_role_requires_a_query() {
    let tmp = tempfile::tempdir().unwrap();
    let out = anycontext(tmp.path())
        .args(["session", "search", "--role", "user"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    // Without a query there is nothing for --role to narrow, so every message
    // of that role would match; clap rejects the combination up front.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--role"), "got: {stderr}");
}

#[test]
fn session_search_without_a_query_reports_no_per_message_hits() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    write_claude_session(home, "-tmp-proj", "sess-1", "do a thing", "done");

    // --project alone qualifies the session; it must not report every message
    // as a match just because there is no text to match against.
    let out = anycontext(home)
        .args(["--format", "json", "session", "search", "--project", "proj"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["matched"], 1);
    assert_eq!(v["results"][0]["match_count"], 0);
    assert!(v["results"][0]["matches"].is_null());
}

#[test]
fn version_flag_and_subcommand_agree() {
    let tmp = tempfile::tempdir().unwrap();
    let flag = anycontext(tmp.path()).arg("--version").output().unwrap();
    assert!(flag.status.success());
    let sub = anycontext(tmp.path()).arg("version").output().unwrap();
    assert!(sub.status.success());
    assert_eq!(
        String::from_utf8_lossy(&flag.stdout).trim(),
        String::from_utf8_lossy(&sub.stdout).trim()
    );
}

#[test]
fn bundled_skills_live_inside_the_published_crate() {
    // `include_str!` in ops/bootstrap.rs must resolve inside this crate's
    // directory: cargo publish builds from a tarball that contains nothing
    // above it, so a path reaching the workspace root breaks the release
    // while compiling fine locally.
    let crate_skills = Path::new(env!("CARGO_MANIFEST_DIR")).join("skills");
    for name in ["anycontext", "recall-history", "resource-conventions"] {
        assert!(
            crate_skills.join(name).join("SKILL.md").is_file(),
            "{name}/SKILL.md must live under crates/anycontext/skills/"
        );
    }
}

#[test]
fn portable_agents_render_and_selective_links_survive_sync() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir_all(home.join(".config/opencode")).unwrap();
    let src = home.join("source");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("portable.md"), "---\nname: portable\ndescription: Reviews code\nmodel: inherit\ntools: Read, Grep\n---\nReview carefully.\n").unwrap();
    anycontext(home)
        .args([
            "manage",
            "add",
            src.to_str().unwrap(),
            "--tools",
            "opencode",
        ])
        .assert()
        .success();
    let target = home.join(".config/opencode/agents/portable.md");
    let rendered = fs::read_to_string(&target).unwrap();
    assert!(rendered.contains("mode: subagent"));
    assert!(!rendered.contains("model: inherit"));
    assert!(!home.join(".claude/agents/portable.md").exists());
    anycontext(home)
        .args(["manage", "verify"])
        .assert()
        .success();
    fs::remove_file(&target).unwrap();
    anycontext(home).args(["sync", "--fast"]).assert().success();
    assert!(target.exists());
    assert!(!home.join(".claude/agents/portable.md").exists());
    anycontext(home)
        .args(["manage", "unlink", "portable", "opencode"])
        .assert()
        .success();
    anycontext(home).args(["sync", "--fast"]).assert().success();
    assert!(!target.exists());
}

/// A store skill with a real copy in Claude Code's directory, tracked and in
/// sync. Returns (store SKILL.md, copy SKILL.md).
fn store_skill_with_copy(home: &Path, name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let store = home.join(".agents").join("skills").join(name);
    fs::create_dir_all(&store).unwrap();
    fs::write(
        store.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: Reconcile test skill\n---\n\nv1\n"),
    )
    .unwrap();
    fs::create_dir_all(home.join(".claude")).unwrap();

    let out = anycontext(home)
        .args(["--format", "json", "sync", "--fast", "--adopt"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let out = anycontext(home)
        .args(["manage", "link", name, "claude-code"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let copy = home.join(".claude").join("skills").join(name);
    assert!(fs::symlink_metadata(&copy).unwrap().file_type().is_dir());
    (store.join("SKILL.md"), copy.join("SKILL.md"))
}

#[test]
fn sync_follows_a_store_update_and_refreshes_the_stale_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (store, copy) = store_skill_with_copy(home, "follow-me");

    // Something other than anycontext updates the store, as a dotfile manager
    // does on every apply.
    let updated = fs::read_to_string(&store).unwrap().replace("v1", "v2");
    fs::write(&store, &updated).unwrap();

    // Before sync: the change is pending, not an integrity issue.
    let out = anycontext(home)
        .args(["--format", "json", "manage", "verify"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "a pending change must not fail verify"
    );
    assert_eq!(stdout_json(&out.stdout), serde_json::json!([]));

    let out = anycontext(home)
        .args(["--format", "json", "sync", "--fast"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["integrity_issues"], 0);
    assert_eq!(v["records_updated"], 1);
    assert_eq!(v["copies_refreshed"], 1);
    assert_eq!(fs::read_to_string(&copy).unwrap(), updated);

    // Nothing is left over for the next run.
    let out = anycontext(home)
        .args(["--format", "json", "sync", "--fast"])
        .output()
        .unwrap();
    let v = stdout_json(&out.stdout);
    assert_eq!(v["integrity_issues"], 0);
    assert_eq!(v["records_updated"], 0);
    assert_eq!(v["copies_refreshed"], 0);
}

#[test]
fn sync_never_overwrites_a_copy_edited_in_place_and_repair_backs_it_up() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (store, copy) = store_skill_with_copy(home, "hands-off");

    fs::write(&copy, "edited in the tool directory\n").unwrap();
    let updated = fs::read_to_string(&store).unwrap().replace("v1", "v2");
    fs::write(&store, &updated).unwrap();

    let out = anycontext(home)
        .args(["--format", "json", "sync", "--fast"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["integrity_issues"], 1);
    assert_eq!(v["copies_refreshed"], 0);
    assert_eq!(
        fs::read_to_string(&copy).unwrap(),
        "edited in the tool directory\n",
        "sync must leave an edited copy alone"
    );

    let out = anycontext(home)
        .args(["--format", "json", "manage", "verify"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "an edited copy is a real issue");
    let issues = stdout_json(&out.stdout);
    assert_eq!(issues.as_array().unwrap().len(), 1);
    assert_eq!(issues[0]["name"], "hands-off (copy in claude-code)");

    let out = anycontext(home)
        .args(["--format", "json", "manage", "verify", "--repair"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["repaired"], 1);
    assert_eq!(fs::read_to_string(&copy).unwrap(), updated);
    let backup = Path::new(v["backup"].as_str().unwrap())
        .join("claude-code")
        .join("hands-off")
        .join("SKILL.md");
    assert_eq!(
        fs::read_to_string(backup).unwrap(),
        "edited in the tool directory\n",
        "repair must keep the replaced copy"
    );

    let out = anycontext(home)
        .args(["--format", "json", "manage", "verify"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(stdout_json(&out.stdout), serde_json::json!([]));
}

#[test]
fn profile_off_unloads_a_skill_from_tools_and_on_brings_it_back() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (_store, copy) = store_skill_with_copy(home, "grouped");
    let (_, loose) = store_skill_with_copy(home, "loose");

    let out = anycontext(home)
        .args([
            "--format",
            "json",
            "profile",
            "create",
            "web",
            "grouped",
            "--description",
            "Website work",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out.stdout);
    // Creating a profile groups resources. It does not unload anything.
    assert_eq!(v["links_suspended"], 0);
    assert!(copy.exists());
    assert!(home.join(".agents").join("profiles.yml").exists());

    let out = anycontext(home)
        .args(["--format", "json", "profile", "off", "web"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["links_suspended"], 1);
    assert_eq!(v["profiles"][0]["name"], "web");
    assert_eq!(v["profiles"][0]["on"], false);
    assert!(!copy.exists(), "the tool copy must be gone");
    assert!(loose.exists(), "a skill in no profile stays linked");
    assert!(
        home.join(".agents/skills/grouped/SKILL.md").exists(),
        "the store keeps the skill"
    );

    // sync must not bring the link back, and must not call its absence an issue.
    let out = anycontext(home)
        .args(["--format", "json", "sync", "--fast"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["links_created"], 0);
    assert_eq!(v["integrity_issues"], 0);
    assert!(!copy.exists());

    // status still reports the link, marked suspended, so nothing mistakes
    // the skill for one that was never linked.
    let out = anycontext(home)
        .args(["--format", "json", "status"])
        .output()
        .unwrap();
    let v = stdout_json(&out.stdout);
    let grouped = v["managed"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "grouped")
        .unwrap();
    assert_eq!(grouped["links"][0]["tool"], "claude-code");
    assert_eq!(grouped["links"][0]["suspended"], true);

    let out = anycontext(home)
        .args(["--format", "json", "profile", "show", "web"])
        .output()
        .unwrap();
    let v = stdout_json(&out.stdout);
    assert_eq!(v["members"][0]["name"], "grouped");
    assert_eq!(v["members"][0]["active"], false);

    let out = anycontext(home)
        .args(["--format", "json", "profile", "on", "web"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["links_restored"], 1);
    assert!(copy.exists(), "turning the profile on restores the copy");
}

#[test]
fn linking_a_skill_whose_profile_is_off_is_recorded_and_applied_later() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let store = home.join(".agents").join("skills").join("later");
    fs::create_dir_all(&store).unwrap();
    fs::write(
        store.join("SKILL.md"),
        "---\nname: later\ndescription: Linked while its profile is off\n---\n",
    )
    .unwrap();
    fs::create_dir_all(home.join(".claude")).unwrap();
    assert!(
        anycontext(home)
            .args(["--format", "json", "sync", "--fast", "--adopt"])
            .output()
            .unwrap()
            .status
            .success()
    );
    // A profile that starts off, as a dotfiles repo would ship it.
    assert!(
        anycontext(home)
            .args(["profile", "create", "heavy", "later", "--off"])
            .output()
            .unwrap()
            .status
            .success()
    );

    let link = home.join(".claude").join("skills").join("later");
    let out = anycontext(home)
        .args(["manage", "link", "later", "claude-code"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        !link.exists(),
        "an off profile keeps the skill out of the tool"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("off in profile heavy"),
        "the reason must be stated"
    );

    assert!(
        anycontext(home)
            .args(["profile", "on", "heavy"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        link.join("SKILL.md").exists(),
        "the recorded link is created"
    );
}

#[test]
fn profile_commands_reject_unknown_names() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let out = anycontext(home)
        .args(["profile", "off", "nope"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let out = anycontext(home)
        .args(["profile", "create", "web", "not-a-skill"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        !home.join(".agents").join("profiles.yml").exists(),
        "a failed create must not write the file"
    );
    let out = anycontext(home)
        .args(["--format", "json", "profile", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(stdout_json(&out.stdout), serde_json::json!([]));
}

#[test]
fn session_archive_survives_source_removal_and_renders_on_demand() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let dir = root.join(".codex/sessions");
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("rollout-2026-01-01T01-02-03-abc.jsonl.zst");
    let raw=br#"{"type":"session_meta","payload":{"id":"abc","cwd":"/tmp","timestamp":"2026-01-01T01:02:03Z"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Check slack routing"}]}}
{"type":"response_item","payload":{"type":"function_call_output","output":"sensitive-tool-data"}}
{"type":"future_event","payload":{"preserve":true}}
"#;
    fs::write(&src, zstd::encode_all(&raw[..], 1).unwrap()).unwrap();
    let run = |args: &[&str]| {
        let out = anycontext(root)
            .args(["--format", "json", "session"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        stdout_json(&out.stdout)
    };
    assert_eq!(run(&["search", "slack"])["matched"], 1);
    assert_eq!(run(&["archive"])["stored"], 1);
    assert_eq!(run(&["archive", "codex"])["unchanged"], 1);
    fs::remove_file(src).unwrap();
    // A damaged neighbor must not hide intact snapshots.
    let damaged = root
        .join(".agents/sessions/archive/v1/codex")
        .join("a".repeat(64));
    fs::create_dir_all(&damaged).unwrap();
    fs::write(damaged.join("meta.json"), "{").unwrap();
    let hits = run(&["search", "--archived", "slack"]);
    assert_eq!(hits["matched"], 1);
    let hit = &hits["results"][0];
    assert_eq!(hit["id"], "abc");
    let path = hit["archive"].as_str().unwrap();
    let folder = Path::new(path).parent().unwrap();
    assert_eq!(
        zstd::decode_all(fs::File::open(folder.join("raw.jsonl.zst")).unwrap()).unwrap(),
        raw
    );
    let export = run(&[
        "export",
        "codex",
        folder.file_name().unwrap().to_str().unwrap(),
        "--archived",
    ]);
    assert!(
        export["markdown"]
            .as_str()
            .unwrap()
            .contains("Check slack routing")
    );
    let brief = run(&["import", "claude", path]);
    let md = fs::read_to_string(brief["path"].as_str().unwrap()).unwrap();
    assert!(md.contains("Check slack routing") && !md.contains("sensitive-tool-data"));
    let full = run(&["import", "claude", path, "--context", "full"]);
    assert!(
        fs::read_to_string(full["path"].as_str().unwrap())
            .unwrap()
            .contains("sensitive-tool-data")
    );
    let old = root.join("handoff.md");
    fs::write(&old, "# Legacy").unwrap();
    let imported = run(&["import", "claude", old.to_str().unwrap()]);
    assert_eq!(
        fs::read_to_string(imported["path"].as_str().unwrap()).unwrap(),
        "# Legacy"
    );
}

#[test]
fn guidance_preview_is_read_only_and_matches_created_files() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("app");
    fs::create_dir_all(root.join("docs/architecture")).unwrap();
    fs::write(
        root.join("docs/architecture/overview.md"),
        "Existing design",
    )
    .unwrap();
    fs::write(root.join("README.md"), "Private release notes").unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["add", "README.md"]);
    git(
        &root,
        &[
            "-c",
            "user.name=Example",
            "-c",
            "user.email=demo@example.org",
            "commit",
            "--no-gpg-sign",
            "-qm",
            "Private commit",
        ],
    );
    let run = |extra: &[&str]| {
        let output = anycontext(home.path())
            .args(["project", "init", "app", "--format", "json"])
            .args(extra)
            .assert()
            .success();
        stdout_json(&output.get_output().stdout)
    };
    let preview = run(&["--dry-run"]);
    assert!(!home.path().join(".agents").exists());
    assert!(!root.join("PRODUCT.md").exists());
    assert_eq!(preview["drafts"].as_array().unwrap().len(), 4);
    assert_eq!(preview["recent_commits"].as_array().unwrap().len(), 1);
    assert!(!preview.to_string().contains("Private"));
    let created = run(&[]);
    assert_eq!(created["drafts"], preview["drafts"]);
    for draft in created["drafts"].as_array().unwrap() {
        let path = root.join(draft["file"].as_str().unwrap());
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            draft["content"].as_str().unwrap()
        );
    }
    assert!(
        fs::read_to_string(root.join("ARCHITECTURE.md"))
            .unwrap()
            .contains("(docs/architecture/overview.md)")
    );
    assert!(run(&[])["drafts"].as_array().unwrap().is_empty());
    anycontext(home.path())
        .args(["project", "check", "app"])
        .assert()
        .code(1);
    assert!(!home.path().join(".agents").exists());
}

#[test]
fn guidance_preserves_existing_files_and_reports_drift() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    fs::write(root.join("AGENTS.md"), "Keep [product](./PRODUCT.md#goals)").unwrap();
    fs::write(root.join("PRODUCT.md"), "People use this CLI.").unwrap();
    let output = anycontext(root)
        .args(["project", "init", "--format", "json"])
        .assert()
        .success();
    let result = stdout_json(&output.get_output().stdout);
    let proposed = result["suggested_links"].as_str().unwrap();
    assert!(!proposed.contains("PRODUCT.md"));
    assert!(proposed.contains("DESIGN.md"));
    assert_eq!(
        fs::read_to_string(root.join("AGENTS.md")).unwrap(),
        "Keep [product](./PRODUCT.md#goals)"
    );
    assert_eq!(
        fs::read_to_string(root.join("PRODUCT.md")).unwrap(),
        "People use this CLI."
    );
    let check = |code| {
        let output = anycontext(root)
            .args(["project", "check", "--format", "json"])
            .assert()
            .code(code);
        stdout_json(&output.get_output().stdout)
    };
    assert!(check(1)["issues"].to_string().contains("Link DESIGN.md"));
    fs::write(
        root.join("AGENTS.md"),
        format!("[goals](PRODUCT.md)\n{proposed}"),
    )
    .unwrap();
    fs::write(root.join("DESIGN.md"), "Keep [help](README.md) available.").unwrap();
    fs::write(root.join("ARCHITECTURE.md"), "Local CLI.").unwrap();
    assert!(check(1)["issues"].to_string().contains("README.md"));
    fs::write(root.join("README.md"), "Help").unwrap();
    assert_eq!(check(0)["ok"], true);
    fs::remove_file(root.join("PRODUCT.md")).unwrap();
    assert!(
        check(1)["issues"]
            .to_string()
            .contains("Missing PRODUCT.md")
    );
}

#[cfg(unix)]
#[test]
fn guidance_refuses_symlink_before_writing() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    std::os::unix::fs::symlink("outside", root.join("AGENTS.md")).unwrap();
    anycontext(root)
        .args(["project", "init"])
        .assert()
        .failure();
    assert!(!root.join("PRODUCT.md").exists());
    assert!(!root.join("outside").exists());
}

#[cfg(unix)]
#[test]
fn guidance_follows_symlinked_guide_inside_project() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("app");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("CLAUDE.md"), "Read [product](PRODUCT.md).").unwrap();
    std::os::unix::fs::symlink("CLAUDE.md", root.join("AGENTS.md")).unwrap();
    anycontext(&root)
        .args(["project", "init"])
        .assert()
        .success();
    assert!(root.join("PRODUCT.md").exists());
    assert_eq!(
        fs::read_to_string(root.join("CLAUDE.md")).unwrap(),
        "Read [product](PRODUCT.md)."
    );

    let outside = home.path().join("outside.md");
    fs::write(&outside, "secret").unwrap();
    fs::remove_file(root.join("AGENTS.md")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("AGENTS.md")).unwrap();
    anycontext(&root)
        .args(["project", "check"])
        .assert()
        .failure();
}

#[test]
fn guidance_scopes_user_session_references_without_publishing_content() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("app");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir(home.path().join("app-old")).unwrap();
    for (id, cwd, prompt) in [
        ("relevant", "app/src", "intent private prompt"),
        ("sibling", "app-old", "intent private sibling"),
        ("agent", "app", "unrelated"),
    ] {
        write_claude_session(home.path(), "-test", id, prompt, "intent private reply");
        let file = home
            .path()
            .join(format!(".claude/projects/-test/{id}.jsonl"));
        let text = fs::read_to_string(&file)
            .unwrap()
            .replace("/tmp/proj", &home.path().join(cwd).to_string_lossy());
        fs::write(file, text).unwrap();
    }
    let output = anycontext(home.path())
        .args([
            "project",
            "init",
            "app",
            "--sessions",
            "intent",
            "--format",
            "json",
        ])
        .assert()
        .success();
    let report = stdout_json(&output.get_output().stdout);
    let refs = report["session_references"].as_array().unwrap();
    assert_eq!(refs.len(), 1, "{report}");
    assert_eq!(refs[0]["id"], "relevant");
    assert!(!report.to_string().contains("private"));
    assert!(!report["drafts"].to_string().contains("relevant"));
}

#[test]
fn guidance_discovery_syncs_all_three_guides() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join("app");
    fs::create_dir_all(root.join(".git")).unwrap();
    anycontext(home)
        .args(["project", "init", "app"])
        .assert()
        .success();
    anycontext(home)
        .args(["project", "sync", root.to_str().unwrap()])
        .assert()
        .success();
    let store = fs::read_dir(home.join(".agents/projects"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    for name in ["PRODUCT.md", "DESIGN.md", "ARCHITECTURE.md"] {
        assert_eq!(
            fs::read(store.join(name)).unwrap(),
            fs::read(root.join(name)).unwrap()
        );
    }
}

#[test]
fn archive_links_nested_agents_and_preserves_legacy_keys() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let run = |args: &[&str]| {
        let out = anycontext(root)
            .args(["--format", "json", "session"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        stdout_json(&out.stdout)
    };
    let codex = root.join(".codex/sessions");
    fs::create_dir_all(&codex).unwrap();
    fs::write(codex.join("main.jsonl"),r#"{"type":"session_meta","payload":{"id":"main","timestamp":"2026-01-01T00:00:00Z"}}
{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","arguments":"{}","call_id":"spawn"}}
{"type":"response_item","timestamp":"2026-01-01T00:01:00Z","payload":{"type":"function_call_output","call_id":"spawn","output":"{\"task_name\":\"/root/check\"}"}}"#).unwrap();
    assert_eq!(run(&["archive"])["stored"], 1);
    let base = root.join(".agents/sessions/archive");
    fs::rename(base.join("v2"), base.join("v1")).unwrap();
    let legacy = fs::read_dir(base.join("v1/codex"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    let child=br#"{"type":"session_meta","payload":{"id":"check","timestamp":"2026-01-02T00:00:00Z","source":{"subagent":{"thread_spawn":{"agent_path":"/root/check","parent_thread_id":"main"}}}}}
{"type":"session_meta","payload":{"id":"main"}}
{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","call_id":"inherited"}}
{"type":"response_item","payload":{"type":"agent_message","recipient":"/root/check","author":"/root","content":[]}}"#;
    fs::write(
        codex.join("check.jsonl.zst"),
        zstd::encode_all(&child[..], 1).unwrap(),
    )
    .unwrap();
    fs::write(codex.join("guardian.jsonl"),r#"{"type":"session_meta","payload":{"id":"guardian","parent_thread_id":"check","source":{"subagent":{"other":"guardian"}}}}"#).unwrap();
    let project = root.join(".claude/projects/test");
    let agents = project.join("root/subagents");
    fs::create_dir_all(agents.join("workflow")).unwrap();
    fs::write(project.join("root.jsonl"),r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"delegate","name":"Agent","input":{}}]}}
{"type":"user","timestamp":"2026-01-01T00:03:00Z","message":{"content":[{"type":"tool_result","tool_use_id":"delegate","content":"done","is_error":true}]}}"#).unwrap();
    fs::write(agents.join("agent-a.jsonl"), "{}").unwrap();
    fs::write(
        agents.join("agent-a.meta.json"),
        r#"{"toolUseId":"delegate","agentType":"reviewer"}"#,
    )
    .unwrap();
    fs::write(agents.join("workflow/agent-b.jsonl"), "{}").unwrap();
    fs::write(
        agents.join("workflow/agent-b.meta.json"),
        r#"{"parentAgentId":"a","spawnDepth":2}"#,
    )
    .unwrap();
    assert_eq!(run(&["export", "codex", "--last"])["id"], "main");
    assert_eq!(run(&["archive"])["stored"], 6);
    assert_eq!(run(&["archive"])["unchanged"], 6);
    assert_eq!(
        run(&["export", "codex", legacy.to_str().unwrap(), "--archived"])["id"],
        "main"
    );
    let hits = run(&["search", "--archived"]);
    assert_eq!(hits["matched"], 6);
    let hit = |id: &str| {
        hits["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["id"] == id)
            .unwrap()
    };
    let session = |id: &str| -> serde_json::Value {
        let file = fs::File::open(hit(id)["archive"].as_str().unwrap()).unwrap();
        serde_json::from_reader(zstd::Decoder::new(file).unwrap()).unwrap()
    };
    assert_eq!(hit("agent-b")["lineage"]["parent"], "agent-a");
    assert_eq!(hit("guardian")["lineage"]["parent"], "check");
    assert_eq!(session("check")["id"], "check");
    assert!(session("check")["delegations"].is_null());
    assert_eq!(session("main")["delegations"][0]["child"], "check");
    assert_eq!(
        session("main")["delegations"][0]["result_at"],
        "2026-01-01T00:01:00Z"
    );
    assert_eq!(session("root")["delegations"][0]["child"], "agent-a");
    assert_eq!(session("root")["delegations"][0]["is_error"], true);
    assert_eq!(session("root")["messages"][1]["role"], "tool");
}

#[test]
fn ranked_search_omits_encoded_media_without_changing_exports_or_turn_indices() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join(".claude/projects/demo");
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("media.jsonl");
    let encoded = "opaqueImageBytes".repeat(12000);
    let rows = [
        serde_json::json!({"type":"user","message":{"content":"Inspect the render"}}),
        serde_json::json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","name":"Read","id":"call","input":{"path":"preview.png"}}
        ]}}),
        serde_json::json!({"type":"user","toolUseResult":{"unused":encoded},"message":{"content":[
            {"type":"tool_result","tool_use_id":"call","content":[
                {"type":"image","source":{"type":"base64","data":encoded,"media_type":"image/png"}},
                {"type":"text","text":"The preview shows saffron tiles"}
            ]}
        ]}}),
        serde_json::json!({"type":"user","message":{"content":"Keep saffron"}}),
        serde_json::json!({"type":"user","message":{"content":"<artifact-content-authored-by-others/>\nThe summarized conversation included saffron"}}),
    ];
    let contents = rows
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&source, &contents).unwrap();
    let search = |args: &[&str]| {
        let out = anycontext(home)
            .args(["session", "search", "--format", "json"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        stdout_json(&out.stdout)
    };
    let result = search(&["saffron", "--ranked", "--role", "tool", "--full"]);
    let hit = &result["results"][0]["matches"][0];
    assert_eq!(hit["index"], 2);
    let excerpt = hit["excerpt"].as_str().unwrap();
    assert!(excerpt.contains("saffron tiles") && excerpt.contains("image/png"));
    assert!(!excerpt.contains("opaqueImageBytes"));
    let prompts = search(&["saffron", "--prompts"]);
    assert_eq!(prompts["results"][0]["match_count"], 1);
    assert_eq!(prompts["results"][0]["matches"][0]["index"], 3);
    assert_eq!(search(&["opaqueImageBytes"])["matched"], 1);
    let export = home.join("full.json");
    anycontext(home)
        .args(["session", "export", "claude", "media", "-o"])
        .arg(&export)
        .assert()
        .success();
    let doc = stdout_json(&fs::read(export).unwrap());
    let original = doc["messages"][2]["content"][0]["content"]
        .as_str()
        .unwrap();
    assert!(original.contains(&encoded));
    assert_eq!(fs::read_to_string(source).unwrap(), contents);
}

#[test]
fn ranked_search_scores_before_limiting_and_keeps_evidence() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    for i in 0..20 {
        write_claude_session(
            home,
            "-tmp-proj",
            &format!("noise-{i}"),
            "a cache entry",
            "cache eviction",
        );
    }
    write_claude_session(
        home,
        "-tmp-proj",
        "decision",
        "eviction for the build caches",
        "done",
    );
    let path = home.join(".claude/projects/-tmp-proj/decision.jsonl");
    let old = fs::read_to_string(&path)
        .unwrap()
        .replace("2026-01-02", "2025-01-02");
    fs::write(path, old).unwrap();
    let out = anycontext(home)
        .args([
            "session",
            "search",
            "how did we cache eviction",
            "--ranked",
            "--role",
            "user",
            "--hits",
            "1",
            "--limit",
            "1",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    let v = stdout_json(&out.stdout);
    assert_eq!(v["scanned"], 21);
    assert_eq!(v["truncated"], false);
    assert_eq!(v["matched"], 1);
    let r = &v["results"][0];
    assert_eq!(r["id"], "decision");
    assert_eq!(r["matches"][0]["role"], "user");
    assert_eq!(r["matches"][0]["index"], 0);
    assert_eq!(
        r["export_command"],
        "anycontext session export claude decision"
    );
}

#[test]
fn ranked_search_handles_corrections_and_obeys_filters() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    write_claude_session(
        home,
        "-tmp-proj",
        "prefs",
        "Consider the old deploy workflow",
        "Always use blue-green deployments",
    );
    let path = home.join(".claude/projects/-tmp-proj/prefs.jsonl");
    let mut text = fs::read_to_string(&path).unwrap();
    let run = |args: &[&str]| {
        let out = anycontext(home)
            .args([
                "session", "search", "--ranked", "--role", "user", "--format", "json",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        stdout_json(&out.stdout)
    };
    assert_eq!(run(&["canary"])["matched"], 0);
    text.push_str(r#"{"type":"user","message":{"content":"Correction: use canary for the deploy workflow."}}"#);
    fs::write(&path, text).unwrap();
    let v = run(&["workflow canary deploy", "--hits", "1"]);
    assert_eq!(v["results"][0]["matches"][0]["index"], 2);
    assert_eq!(v["results"][0]["match_count"], 2);
    assert_eq!(run(&["CANARY", "--case-sensitive"])["matched"], 0);
    assert_eq!(run(&["canary", "--project", "unrelated"])["matched"], 0);
    assert_eq!(run(&["canary", "--scan", "0"])["scanned"], 0);
    assert_eq!(run(&["canary", "--limit", "0"])["matched"], 0);
    assert_eq!(
        run(&["canary", "--hits", "0"])["results"][0]["match_count"],
        1
    );
    assert_eq!(run(&["canary", "--file", "lib.rs"])["matched"], 0);
    assert_eq!(run(&["canary", "--tool-used", "Bash"])["matched"], 0);
}

#[test]
fn ranked_search_rejects_ambiguous_modes_and_empty_queries() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [&[][..], &["--regex", "thing"], &["what is the"], &["..."]] {
        anycontext(tmp.path())
            .args(["session", "search", "--ranked"])
            .args(args)
            .assert()
            .failure();
    }
}

#[test]
fn ranked_archive_consolidates_only_proven_revisions() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let run = |args: &[&str]| {
        let out = anycontext(home)
            .args(["--format", "json", "session"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        stdout_json(&out.stdout)
    };
    for prompt in ["deploy using blue", "deploy using green"] {
        write_claude_session(home, "-tmp-proj", "prefs", prompt, "done");
        assert_eq!(run(&["archive", "claude"])["stored"], 1);
    }
    let search = || run(&["search", "deploy", "--archived", "--ranked"]);
    let v = search();
    assert_eq!(v["scanned"], 1);
    assert_eq!(
        v["results"][0]["matches"][0]["excerpt"],
        "deploy using green"
    );
    assert!(
        v["results"][0]["export_command"]
            .as_str()
            .unwrap()
            .ends_with("--archived")
    );
    assert_eq!(run(&["search", "blue", "--archived"])["matched"], 1);
    assert_eq!(
        run(&["search", "blue", "--archived", "--ranked"])["matched"],
        0
    );
    write_claude_session(home, "-tmp-other", "prefs", "deploy checkpoint", "done");
    assert_eq!(run(&["archive", "claude"])["stored"], 1);
    assert_eq!(
        search()["matched"],
        3,
        "different sources sharing an ID are ambiguous"
    );
}

#[test]
fn ranked_excerpt_uses_the_tightest_span_and_keeps_unicode_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let prompt = format!(
        "İstanbul cache {}東京 cache_invalidation",
        "filler ".repeat(60)
    );
    write_claude_session(home, "-tmp-proj", "span", &prompt, "does not match");
    let out = anycontext(home)
        .args([
            "session",
            "search",
            "--ranked",
            "invalidation cache",
            "--format",
            "json",
            "--context",
            "32",
        ])
        .output()
        .unwrap();
    let v = stdout_json(&out.stdout);
    let excerpt = v["results"][0]["matches"][0]["excerpt"].as_str().unwrap();
    assert!(excerpt.contains("東京 cache_invalidation"), "{excerpt}");
}

#[test]
fn ranked_reply_can_outrank_its_prompt_without_changing_the_session_rank() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    write_claude_session(
        home,
        "-tmp-proj",
        "reply",
        "Which queue stores messages?",
        "The retry queue stores failed messages.",
    );
    let out = anycontext(home)
        .args([
            "session",
            "search",
            "--ranked",
            "where are messages stored in the queue",
            "--format",
            "json",
            "--hits",
            "1",
        ])
        .output()
        .unwrap();
    let v = stdout_json(&out.stdout);
    assert_eq!(v["results"][0]["matches"][0]["role"], "assistant");
    assert_eq!(v["results"][0]["match_count"], 2);
}

#[test]
fn ranked_search_recovers_long_word_typos_and_respects_exact_case() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    write_claude_session(
        home,
        "-tmp-proj",
        "notes",
        "Archive the notebook prototype",
        "done",
    );
    for query in ["noteebook", "notebook", "notbeook"] {
        let out = anycontext(home)
            .args(["session", "search", "--ranked", query, "--format", "json"])
            .output()
            .unwrap();
        assert_eq!(stdout_json(&out.stdout)["matched"], 1, "{query}");
    }
    for mode in [&["--ranked", "--case-sensitive"][..], &[]] {
        let out = anycontext(home)
            .args(["session", "search", "noteebook", "--format", "json"])
            .args(mode)
            .output()
            .unwrap();
        assert_eq!(stdout_json(&out.stdout)["matched"], 0);
    }
}

#[test]
fn session_export_json_files_round_trip_through_import() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    write_claude_session(home, "-demo", "abc", "please investigate", "report");
    for name in ["session.json", "session.json.zst", "handoff.md"] {
        let out = anycontext(home)
            .args([
                "session", "export", "claude", "abc", "--format", "json", "-o", name,
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(stdout_json(&out.stdout)["path"], name);
        let bytes = fs::read(home.join(name)).unwrap();
        if name.ends_with(".md") {
            assert!(bytes.starts_with(b"# Session Handoff"));
            continue;
        }
        #[cfg(unix)]
        assert_eq!(
            fs::metadata(home.join(name)).unwrap().permissions().mode() & 0o077,
            0
        );
        let data = if name.ends_with(".zst") {
            zstd::decode_all(&bytes[..]).unwrap()
        } else {
            bytes
        };
        let session = stdout_json(&data);
        assert_eq!(
            session["messages"][0]["content"][0]["text"],
            "please investigate"
        );
        let handoff = anycontext(home)
            .args(["session", "import", "codex", name, "--format", "json"])
            .output()
            .unwrap();
        assert!(
            handoff.status.success(),
            "{}",
            String::from_utf8_lossy(&handoff.stderr)
        );
        let path = stdout_json(&handoff.stdout);
        assert!(
            fs::read_to_string(path["path"].as_str().unwrap())
                .unwrap()
                .contains("please investigate")
        );
    }
}

#[test]
fn prompt_search_omits_child_context_and_finds_modern_codex_headers() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join(".codex/sessions");
    fs::create_dir_all(&dir).unwrap();
    let message = |text: &str| {
        format!(
            "{}\n",
            serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":text}]}})
        )
    };
    let header = |id: &str, parent: Option<&str>| {
        format!(
            "{}\n",
            serde_json::json!({"type":"session_meta","payload":{"id":id,"parent_thread_id":parent,"cwd":"/demo","timestamp":"2026-12-25T01:02:03Z"}})
        )
    };
    let main = header("root", None)
        + &message("# AGENTS.md instructions")
        + &"{}\n".repeat(22)
        + &message("discuss cache eviction")
        + &message("This session is being continued from a previous conversation about cache")
        + &message("cache delivery");
    fs::write(
        dir.join("root.jsonl.zst"),
        zstd::encode_all(main.as_bytes(), 1).unwrap(),
    )
    .unwrap();
    fs::write(
        dir.join("child.jsonl"),
        header("child", Some("root")) + &message("cache child copy"),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = anycontext(home)
            .args(["--format", "json", "sessions"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        stdout_json(&out.stdout)
    };
    let list = run(&["list", "codex", "--since", "all", "--limit", "all"]);
    assert_eq!(list, run(&["list", "--source", "codex"]));
    let root = list
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "root")
        .unwrap();
    assert_eq!(root["first_prompt"], "discuss cache eviction");
    let v = run(&[
        "search",
        "--prompts",
        "--limit",
        "all",
        "--hits",
        "all",
        "--since",
        "all",
        "--scan",
        "all",
    ]);
    assert_eq!(v["candidates"], 1);
    assert_eq!(v["results"][0]["match_count"], 2);
    assert_eq!(v["results"][0]["matches"][1]["index"], 2);
    assert_eq!(run(&["search", "cache", "--role", "user"])["matched"], 2);
    assert_eq!(
        run(&["search", "cache", "--prompts", "--ranked"])["results"][0]["match_count"],
        2
    );
    anycontext(home)
        .args([
            "session",
            "search",
            "cache",
            "--prompts",
            "--role",
            "assistant",
        ])
        .assert()
        .failure();
}

#[test]
fn session_search_large_limit_expands_only_an_implicit_scan_budget() {
    let tmp = tempfile::tempdir().unwrap();
    for i in 0..502 {
        write_claude_session(
            tmp.path(),
            "-demo",
            &format!("item-{i}"),
            "archive prompts",
            "response",
        );
    }
    let run = |args: &[&str]| {
        let out = anycontext(tmp.path())
            .args([
                "--format",
                "json",
                "session",
                "search",
                "--prompts",
                "--limit",
                "100000",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        stdout_json(&out.stdout)
    };
    let v = run(&[]);
    assert_eq!(v["scanned"], 502);
    assert_eq!(v["truncated"], false);
    let limited = run(&["--scan", "7"]);
    assert_eq!(limited["scanned"], 7);
    assert_eq!(limited["truncated"], true);
}

#[test]
fn history_search_opens_exact_markdown_versions_only_when_requested() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join(".agents/sessions/history/claude-code/demo");
    fs::create_dir_all(dir.join("raw")).unwrap();
    let body = "# Deployment notes\n\n- Created: 2026-01-02 03:04 UTC\n- Folder: /projects/constellation\n- Session id: example\n\n## User\n\n*2026-01-02 03:05*\n\nUse canary releases.\n\n## Claude\n\n*2026-01-02 03:06*\n\n## User\n\nNo change until review.\n";
    for name in ["original.md", "copy.md"] {
        fs::write(dir.join(name), body).unwrap();
    }
    fs::write(dir.join("changed.md"), body.replace("canary", "staged")).unwrap();
    for name in ["INDEX.md", "raw/other.md", "../../notes.md"] {
        fs::write(dir.join(name), body.replace("canary", "excluded")).unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("INDEX.md"), dir.join("linked.md")).unwrap();
    let run = |args: &[&str]| {
        let out = anycontext(home)
            .args(["session", "--format", "json"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        stdout_json(&out.stdout)
    };
    assert_eq!(run(&["search", "releases"])["matched"], 0);
    assert_eq!(run(&["search", "releases", "--archived"])["matched"], 0);
    let results = run(&[
        "search",
        "--history",
        "--source",
        "claude",
        "--project",
        "constellation",
        "--prompts",
        "--since",
        "2026-01-02",
        "--until",
        "2026-01-03",
        "--ranked",
        "releases",
    ]);
    assert_eq!(results["candidates"], 2);
    assert_eq!(results["matched"], 2);
    for result in results["results"].as_array().unwrap() {
        assert_eq!(result["id"], "example");
        assert_eq!(result["message_count"], 2);
        assert_eq!(result["match_count"], 1);
        assert_eq!(result["matches"][0]["timestamp"], "2026-01-02T03:05:00Z");
        let export = result["export_command"]
            .as_str()
            .unwrap()
            .split_whitespace()
            .skip(2)
            .collect::<Vec<_>>();
        let rendered = run(&export);
        let md = rendered["markdown"].as_str().unwrap();
        assert!(md.contains(result["matches"][0]["excerpt"].as_str().unwrap()));
        assert!(md.contains("No change until review."));
        assert!(!md.contains("excluded"));
    }
    let listed = run(&["search", "--history"]);
    assert_eq!(listed["scanned"], 0);
    assert!(
        listed["results"][0]["export_command"]
            .as_str()
            .unwrap()
            .ends_with("--history")
    );
    for args in [
        &["search", "--history", "--archived"][..],
        &["export", "--history", "../", "path"],
        &["export", "--history", "claude", "example"],
    ] {
        anycontext(home)
            .arg("session")
            .args(args)
            .assert()
            .failure();
    }
}

#[test]
fn history_search_handles_long_titles_and_explicit_utc_turns() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join(".agents/sessions/history/codex");
    fs::create_dir_all(&dir).unwrap();
    let body = format!(
        "# {}\n\n- Created: 2026-01-01 01:02 UTC\n- Thread id: long-title\n\n## User\n\n*2026-01-01 03:04 UTC*\n\nChoose coral.\n",
        "界".repeat(180_000)
    );
    fs::write(dir.join("chat.md"), body).unwrap();
    let out = anycontext(home)
        .args([
            "session",
            "search",
            "--history",
            "coral",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let report = stdout_json(&out.stdout);
    let result = &report["results"][0];
    assert_eq!(result["id"], "long-title");
    assert_eq!(result["summary"].as_str().unwrap().chars().count(), 240);
    assert_eq!(result["matches"][0]["timestamp"], "2026-01-01T03:04:00Z");
}

#[test]
fn ranked_history_distinguishes_a_reply_from_its_embedded_tool_log() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join(".agents/sessions/history/codex");
    fs::create_dir_all(&dir).unwrap();
    for (id, text) in [
        (
            "log",
            "Checking.\n\n[external_agent_tool_call: Bash]\ncommand: mv satellite archive\n[/external_agent_tool_call]\n[external_agent_tool_result]\nsatellite archive satellite archive\n[/external_agent_tool_result]",
        ),
        (
            "reply",
            "[external_agent_tool_call: Bash]\ncommand: pwd\n[/external_agent_tool_call]\n\nWe chose to archive the satellite project.",
        ),
    ] {
        let body = format!(
            "# Plan\n\n- Created: 2026-01-01T12:00:00Z\n- Thread id: {id}\n\n## Assistant\n\n*2026-01-01T12:01:00Z*\n\n{text}\n"
        );
        fs::write(dir.join(format!("{id}.md")), body).unwrap();
    }
    let out = anycontext(home)
        .args([
            "session",
            "search",
            "--history",
            "--ranked",
            "satellite archive",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    assert_eq!(v["matched"], 2);
    assert_eq!(v["results"][0]["id"], "reply");
    assert_eq!(v["results"][1]["id"], "log");
}

#[test]
fn history_ranking_uses_the_project_only_to_disambiguate_text_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join(".agents/sessions/history/codex");
    fs::create_dir_all(&dir).unwrap();
    for (id, folder, text) in [
        ("ordinary", "station", "We can retire it"),
        ("target", "satellite", "We can retire it"),
        ("missing", "satellite", "No change today"),
    ] {
        let body = format!(
            "# Plan\n\n- Created: 2026-01-01T12:00:00Z\n- Thread id: {id}\n- Folder: ~/code/{folder}\n\n## User\n\n*2026-01-01T12:01:00Z*\n\n{text}\n"
        );
        fs::write(dir.join(format!("{id}.md")), body).unwrap();
    }
    for query in [
        "why retire satellite",
        "why retire satelllite",
        "why retire satelilte",
    ] {
        let out = anycontext(home)
            .args([
                "session",
                "search",
                "--history",
                "--ranked",
                "--prompts",
                query,
                "--format",
                "json",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        let v = stdout_json(&out.stdout);
        assert_eq!(v["matched"], 2, "{query}");
        assert_eq!(v["results"][0]["id"], "target", "{query}");
    }
}

#[cfg(unix)]
#[test]
fn bootstrap_does_not_replace_untracked_recall_skill_links() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let original = home.join("personal");
    fs::create_dir_all(&original).unwrap();
    fs::write(original.join("SKILL.md"), "my local skill").unwrap();
    let dir = home.join(".codex/skills");
    fs::create_dir_all(&dir).unwrap();
    let skill = dir.join("recall-history");
    std::os::unix::fs::symlink(&original, &skill).unwrap();
    for _ in 0..2 {
        let out = anycontext(home)
            .args([
                "bootstrap",
                "--tools",
                "codex,claude-code",
                "--format",
                "json",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        let v = stdout_json(&out.stdout);
        let r = v["skills"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == "recall-history")
            .unwrap();
        assert_eq!(r["linked"], serde_json::json!(["claude-code"]));
        assert_eq!(fs::read_link(&skill).unwrap(), original);
        assert!(
            home.join(".claude/skills/recall-history/SKILL.md")
                .is_file()
        );
    }
}

#[test]
fn bootstrap_keeps_edited_recall_copies_and_store_skills() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let install = || {
        let out = anycontext(home)
            .args([
                "bootstrap",
                "--tools",
                "codex,claude-code",
                "--format",
                "json",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        stdout_json(&out.stdout)
    };
    install();
    let edited = home.join(".codex/skills/recall-history/SKILL.md");
    let shared = home.join(".agents/skills/anycontext/SKILL.md");
    fs::write(&edited, "local changes").unwrap();
    fs::write(&shared, "edited store").unwrap();
    let result = install();
    let status = |name: &str| {
        result["skills"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .unwrap()
    };
    assert_eq!(
        status("recall-history")["linked"],
        serde_json::json!(["claude-code"])
    );
    assert_eq!(status("anycontext")["status"], "skipped");
    assert_eq!(fs::read_to_string(edited).unwrap(), "local changes");
    assert_eq!(fs::read_to_string(shared).unwrap(), "edited store");
}

#[test]
fn ranked_prompts_break_ties_with_later_corrections_and_keep_specific_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    write_claude_session(
        home,
        "-demo",
        "delivery",
        "Use amber for invoice alerts.",
        "noted",
    );
    let path = home.join(".claude/projects/-demo/delivery.jsonl");
    let text = fs::read_to_string(&path).unwrap()
        + r#"{"type":"user","message":{"content":"Use green for invoice alerts."}}"#;
    fs::write(path, text).unwrap();
    let first = |query: &str, flags: &[&str]| {
        let out = anycontext(home)
            .args([
                "session", "search", query, "--ranked", "--format", "json", "--hits", "1",
            ])
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success());
        stdout_json(&out.stdout)["results"][0]["matches"][0]["index"]
            .as_u64()
            .unwrap()
    };
    for flags in [&[][..], &["--prompts"], &["--role", "user"]] {
        assert_eq!(first("invoice alerts", flags), 2);
        assert_eq!(first("original invoice alerts", flags), 0);
        assert_eq!(first("amber invoice alerts", flags), 0);
    }
}

#[test]
fn ranked_cross_thread_updates_respect_topic_dates_and_limits() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join(".claude/projects/demo");
    fs::create_dir_all(&dir).unwrap();
    let add = |id: &str, date: &str, cwd: &str, text: &str| {
        let msg = serde_json::json!({
            "type": "user", "cwd": cwd, "timestamp": format!("{date}T16:00:00Z"),
            "message": {"content": text}
        });
        fs::write(dir.join(format!("{id}.jsonl")), format!("{msg}\n")).unwrap();
    };
    let top = |query: &str, flags: &[&str]| {
        let out = anycontext(home)
            .args([
                "session", "search", query, "--ranked", "--format", "json", "--limit", "1",
            ])
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success());
        let report = stdout_json(&out.stdout);
        assert_eq!(report["truncated"], false);
        report["results"][0]["id"].as_str().unwrap().to_owned()
    };
    add(
        "original",
        "2026-01-01",
        "/demo",
        "Send invoice alerts by mail.",
    );
    add(
        "update",
        "2026-01-03",
        "/demo",
        "For invoice notifications, use chat for alerts instead.",
    );
    for flags in [
        &[][..],
        &["--prompts"],
        &["--role", "user"],
        &["--hits", "0"],
    ] {
        assert_eq!(top("invoice alerts", flags), "update");
        assert_eq!(top("original invoice alerts", flags), "original");
        assert_eq!(top("mail invoice alerts", flags), "original");
    }
    assert_eq!(
        top("invoice alerts", &["--until", "2026-01-02"]),
        "original"
    );
    // A thread can start first and contain the most recent decision.
    let change = fs::read_to_string(dir.join("update.jsonl")).unwrap();
    add("update", "2025-12-20", "/demo", "Review billing.");
    let intro = fs::read_to_string(dir.join("update.jsonl")).unwrap();
    let second = |text: &str| {
        let next = change.replace(
            "For invoice notifications, use chat for alerts instead.",
            text,
        );
        fs::write(dir.join("update.jsonl"), format!("{intro}{next}")).unwrap();
        top("invoice alerts", &["--prompts"])
    };
    assert_eq!(second("Correction: send invoice alerts by chat."), "update");
    assert_eq!(second("Use chat for invoice alerts instead."), "update");
    assert_eq!(
        second("I changed my mind. Invoice alerts should use chat."),
        "update"
    );
    assert_eq!(
        second("Para el próximo envío: invoice alerts van al chat."),
        "update"
    );
    assert_eq!(
        second("Pricing is final. What about invoice alerts?"),
        "original"
    );
    assert_eq!(
        second("Maybe test invoice alerts by SMS someday."),
        "original"
    );
    assert_eq!(second("What happened to the invoice alerts?"), "original");
    fs::write(dir.join("update.jsonl"), change).unwrap();
    add(
        "other",
        "2026-01-04",
        "/other",
        "For invoice notifications, use text for alerts instead.",
    );
    assert_eq!(top("invoice alerts", &[]), "update");
    add(
        "dump",
        "2026-01-05",
        "/demo",
        &format!("invoice alerts {}", "pasted log ".repeat(5000)),
    );
    assert_eq!(top("invoice alerts", &[]), "update");
    assert_eq!(top("invoice alerts", &["--project", "/other"]), "other");
    for echo in [
        "Do you recall how we send invoice alerts?",
        "Recall this, invoice alerts.",
        "Earlier topic: invoice alerts.",
        "Invoice alerts",
        "Remember the invoice alerts",
        "Do you remember our invoice alerts",
        "Sujet précédent：invoice alerts",
        "What did I choose for invoice alerts?",
    ] {
        add("asked", "2026-01-06", "/demo", echo);
        assert_eq!(
            top("invoice alerts", &["--prompts", "--project", "/demo"]),
            "update"
        );
    }
    // The same opening word can be a noun in a new instruction.
    add(
        "asked",
        "2026-01-06",
        "/demo",
        "Recall notices for invoice alerts now go to legal.",
    );
    assert_eq!(
        top("invoice alerts", &["--prompts", "--project", "/demo"]),
        "asked"
    );
}

#[test]
fn ranked_search_keeps_the_user_decision_among_assistant_restatements() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    write_claude_session(
        home,
        "-demo",
        "topic",
        "I prefer canary for deploys.",
        "Use canary rollout for production deploys.",
    );
    let path = home.join(".claude/projects/-demo/topic.jsonl");
    let text = fs::read_to_string(&path).unwrap()
        + &format!("{}\n",r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Canary rollout for production deploys."}]}}"#).repeat(6);
    fs::write(path, text).unwrap();
    let out = anycontext(home)
        .args([
            "session",
            "search",
            "canary rollout production deploys",
            "--ranked",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = stdout_json(&out.stdout);
    let matches = v["results"][0]["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 3);
    assert!(matches.iter().any(|m| m["role"] == "user"));
}
