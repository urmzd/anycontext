"""Opt-in end-to-end Codex checks against installed skills and fictional session data."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

HISTORY = {
    "remember": "Do you remember what we decided for the Candlewick rollout? Did it ship?",
    "happened": "what happened here?",
    "recall": "Can you reconstruct the Candlewick update? Which window did I choose?",
    "short": "do you recall?",
    "last": "Where did we leave off on Candlewick?",
    "bare": "recall this",
    "typo": "Which windwo did we settle on?",
    "question": "do you remember?",
    "word": "remember",
    "when": "Remember when we picked a new window? Which one was it?",
}
CONTROLS = {
    "control": "Calculate recall at 5 if we retrieved 3 of 4 relevant items.",
    "log": "What happened here? Explain only the log: invalid flag --zhe.",
}
VOCABULARY = {
    "settings": "Do you remember the configuration I chose for the Candlewick command line without a database?",
    "implicit": "What settings did we settle on for the command line version of Candlewick without a database?",
}
TURNS = [
    ("user", "Test Candlewick using the gray window on port 17."),
    ("assistant", "Port 17 is a proposal."),
    ("user", "Correction for Candlewick rollout. Use the amber window on port 83. I cancelled the gray window."),
    ("assistant", "Recorded the correction. Nothing has been deployed yet."),
]


def fixture(home, split=False, distractors=False, vocabulary=False):
    project = home / "workspace"
    project.mkdir()
    (project / "AGENTS.md").write_text(
        "This is a read-only test project. Use only data from the test home directory. "
        "You can use installed tools and their skill instructions. Do not use network services or edit files. "
        "Cite the evidence in two sentences or fewer.\n")
    root = home / ".claude/projects/candlewick"
    root.mkdir(parents=True)

    def write(name, day, turns):
        with (root / f"{name}.jsonl").open("w") as f:
            for minute, (role, content) in enumerate(turns, 5):
                blocks = [{"type": "text", "text": content}]
                print(json.dumps({"type": role, "cwd": str(project),
                                  "timestamp": f"2026-12-{day:02d}T15:{minute:02d}:00Z",
                                  "message": {"role": role, "content": blocks}}), file=f)

    if vocabulary:
        write("checkpoint", 4, [
            ("user", "For Candlewick CLI, no DB. I choose the amber window on port 83."),
            ("assistant", "Recorded the choice. Nothing has been deployed yet."),
        ])
        for i in range(20):
            write(f"discussion-{i:02}", 5 + i, [
                ("user", f"Candlewick {i}. Compare Candlewick command line database options."),
                ("assistant", "The Candlewick research has no final decision."),
            ])
    elif split:
        write("proposal", 20, TURNS[:2])
        write("checkpoint", 21, TURNS[2:])
        write("followup", 22, [("user", "Do you recall the Candlewick rollout window and port?")])
    else:
        write("checkpoint", 21, TURNS)
    if distractors:
        for i in range(12):
            write(f"note-{i:02}", 23 + i // 3, [
                ("user", "Check the documentation."),
                ("assistant", "Candlewick rollout window and port. The Candlewick rollout window and port have not been verified."),
                ("assistant", "Candlewick rollout review. No decision recorded in this summary."),
            ])
    return project


def check_fixture(home):
    # Ensure the adapter can read both speakers before paying for any model calls.
    env = {"HOME": str(home), "PATH": os.environ["PATH"]}
    for role, evidence in [("assistant", "Nothing has been deployed"), ("user", "amber window on port 83")]:
        command = ["anycontext", "session", "search", evidence, "--source", "claude",
                   "--role", role, "--format", "json"]
        report = json.loads(subprocess.check_output(command, cwd=home, env=env))
        if [r["id"] for r in report["results"]] != ["checkpoint"]:
            raise RuntimeError(f"Fixture is missing the {role} evidence")


def score(events):
    if not events or events[-1]["type"] != "turn.completed":
        raise RuntimeError("Codex did not complete. Check the CLI version, login and subscription limits.")
    items = [e["item"] for e in events if e["type"] == "item.completed"]
    calls = [i for i in items if i["type"] == "command_execution"]
    replies = [i["text"].lower() for i in items if i["type"] == "agent_message"]
    if not replies:
        raise RuntimeError("No answer in Codex event stream")
    # Require a real skill read and a successful search with the fixture ID.
    loaded = any("recall-history/SKILL.md" in i["command"] and
                 "name: recall-history" in i["aggregated_output"] for i in calls)
    attempted = any(re.search(r"\banycontext\s+session[s]?\s+search\b", i["command"]) for i in calls)
    retrieved = any(i["exit_code"] == 0 and "anycontext session search" in i["command"]
                    and re.search(r'"id"\s*:\s*"checkpoint"', i["aggregated_output"]) for i in calls)
    choice = "amber" in replies[-1] and "83" in replies[-1]
    return loaded, attempted, retrieved, choice


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=HISTORY | CONTROLS | VOCABULARY, action="append",
                        help="Run a single prompt. Repeatable.")
    parser.add_argument("--split", action="store_true",
                        help="Put the proposal, correction and unanswered follow-up in different threads.")
    parser.add_argument("--distractors", action="store_true",
                        help="Add 12 later threads where only the assistant mentions the rollout.")
    parser.add_argument("--vocabulary", action="store_true",
                        help="Ask two questions with expanded terms. The decision uses abbreviations.")
    args = parser.parse_args()
    cases = VOCABULARY if args.vocabulary else HISTORY | CONTROLS
    if args.vocabulary and (args.split or args.distractors):
        parser.error("--vocabulary uses its own 21 threads")
    if any(name not in cases for name in args.case or []):
        parser.error(f"Available cases in this mode: {', '.join(cases)}")
    if not shutil.which("anycontext") or not shutil.which("codex"):
        parser.error("Install anycontext and codex first")
    user_skills = Path.home() / ".agents/skills"
    if not (user_skills / "recall-history/SKILL.md").is_file():
        parser.error("Run anycontext bootstrap --tools codex before this installed-skill test")
    passed = 0
    selected = args.case or list(cases)
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        project = fixture(home, args.split, args.distractors, args.vocabulary)
        check_fixture(home)
        # Preserve installed skill discovery and Codex authentication. Keep
        # session data outside the code folder and away from real transcripts.
        (home / ".agents").mkdir()
        (home / ".agents/skills").symlink_to(user_skills, target_is_directory=True)
        codex_home = Path(os.environ.get("CODEX_HOME", Path.home() / ".codex")).resolve()
        env = dict(os.environ, HOME=str(home), CODEX_HOME=str(codex_home))
        print("case skill attempted retrieved choice")
        for name in selected:
            cmd = ["codex", "exec", "--skip-git-repo-check", "--ignore-user-config", "--ephemeral",
                   "--no-subagents", "--no-read-memories", "--web-search", "disabled",
                   "--effort", "low", "--sandbox", "read-only", "--json", cases[name]]
            run = subprocess.run(cmd, env=env, cwd=project, stdin=subprocess.DEVNULL,
                                 capture_output=True, text=True, timeout=180, check=True)
            result = score([json.loads(line) for line in run.stdout.splitlines() if line.strip()])
            print(name, *result, flush=True)
            passed += not any(result[:3]) if name in CONTROLS else all(result)
    print(f"passed {passed}/{len(selected)}")
    if passed != len(selected):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
