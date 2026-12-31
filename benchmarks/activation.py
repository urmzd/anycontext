"""Opt-in Claude routing checks. Each synthetic case uses one model turn, with Skill as the only tool."""
import argparse
from collections import Counter
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

CASES = Path(__file__).with_name("activation.json")


def bootstrap(binary, root, extra):
    (root / ".claude").mkdir()
    subprocess.run([binary, "bootstrap", "--tools", "claude-code", "--format", "json"],
                   cwd=root, env={"HOME": str(root), "PATH": os.defpath}, capture_output=True, check=True)
    skills = root / ".claude/skills"
    for source in extra:
        dest = skills / source.name
        dest.mkdir()
        shutil.copyfile(source / "SKILL.md", dest / "SKILL.md")
    return {s.name for s in skills.iterdir() if (s / "SKILL.md").is_file()}


def select(root, model, prompt, expected_skills):
    # No shell, filesystem or MCP tools. Score a real Skill call, never a claim
    # in the answer. Discard model output and fail closed on provider errors.
    cmd = ["claude", "-p", "--model", model, "--setting-sources", "project",
           "--strict-mcp-config", "--permission-mode", "dontAsk", "--no-session-persistence",
           "--system-prompt-snapshot", "off", "--tools", "Skill", "--allowedTools", "Skill",
           "--max-turns", "1", "--max-budget-usd", "0.12", "--output-format", "stream-json",
           "--verbose", "--", prompt]
    run = subprocess.run(cmd, capture_output=True, text=True, cwd=root, timeout=90)
    events = [json.loads(line) for line in run.stdout.splitlines() if line.startswith("{")]
    init = next((e for e in events if e.get("subtype") == "init"), {})
    result = next((e for e in events if e.get("type") == "result"), {})
    missing = expected_skills.difference(init.get("skills", []))
    if missing:
        raise RuntimeError(f"Missing skills in Claude listing: {sorted(missing)}")
    if result.get("subtype") not in ("success", "error_max_turns") or not result.get("total_cost_usd"):
        raise RuntimeError("Invalid Claude run. Check CLI version, login and subscription limits.")
    selected = [b["input"]["skill"] for e in events if e["type"] == "assistant"
                for b in e["message"]["content"] if b["type"] == "tool_use" and b.get("name") == "Skill"]
    return init["model"], selected


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--model", default="sonnet")
    parser.add_argument("--competitor", type=Path, action="append", default=[],
                        help="Include another trusted skill directory in the test catalog")
    parser.add_argument("--case", action="append", help="Run only these case IDs")
    args = parser.parse_args()
    cases = json.loads(CASES.read_text())
    if args.case:
        missing = set(args.case) - {c[0] for c in cases}
        if missing:
            parser.error(f"Unknown cases: {sorted(missing)}")
        cases = [c for c in cases if c[0] in args.case]
    counts = Counter()
    with tempfile.TemporaryDirectory() as home:
        root = Path(home)
        expected = bootstrap(args.binary.resolve(), root, args.competitor)
        for label, positive, prompt in cases:
            model, selected = select(root, args.model, prompt, expected)
            called = bool({"anycontext", "recall-history"}.intersection(selected))
            counts[positive, called] += 1
            print(label, model, "expected" if positive == called else "miss", selected, flush=True)
    for want in (True, False):
        print("history" if want else "control", counts[want, True], "activated out of",
              counts[want, True] + counts[want, False])


if __name__ == "__main__":
    main()
