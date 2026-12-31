"""Replay changing preferences, snapshot consolidation and historical recovery offline."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

TOPICS = ("iris", "orchid", "pine", "maple", "cedar", "elm", "spruce", "oak", "willow", "birch", "lilac", "fern")
CHANGES = (
    "For {topic}, set the delivery method to {value}.",
    "Correction for {topic}. Use {value} for delivery instead.",
    "I changed my mind about {topic} delivery. Use {value}.",
    "From now on, the delivery method for {topic} is {value}.",
)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve()
    with tempfile.TemporaryDirectory() as home:
        root = Path(home) / ".claude/projects/demo"
        root.mkdir(parents=True)

        def cli(*commands):
            return json.loads(subprocess.check_output(
                [binary, "session", "--format", "json", *commands], cwd=home,
                env={"HOME": home, "RAYON_NUM_THREADS": "3", "PATH": os.defpath}))

        def search(query, *flags):
            return cli("search", query, "--limit", "all", "--hits", "all", *flags)

        def score(topic, value, *flags):
            found = search(f"{topic} delivery method", "--ranked", *flags)["results"]
            if not found or found[0]["id"] != topic:
                return 0, 0
            matches = found[0]["matches"]
            return tuple(int(any(value in m["excerpt"] for m in matches[:k])) for k in (1, 3))

        # Append corrections without deleting earlier instructions.
        modes = {"live": (), "snapshot": ("--archived",), "prompts": ("--prompts",),
                 "snapshot-prompts": ("--archived", "--prompts")}
        scores = {mode: [] for mode in modes}
        for step, template in enumerate(CHANGES):
            active = {}
            for i, topic in enumerate(TOPICS):
                value = f"channel{(i * 13 + step * 17) % 101:03}"
                active[topic] = value
                message = template.format(topic=topic, value=value)
                with (root / f"{topic}.jsonl").open("a") as f:
                    print(json.dumps({"type": "user", "cwd": "/demo",
                                      "timestamp": f"2026-01-0{step + 1}T00:00:00Z",
                                      "message": {"content": message}}), file=f)
            assert cli("archive", "claude")["stored"] == len(TOPICS)
            for topic, value in active.items():
                for mode, flags in modes.items():
                    scores[mode].append(score(topic, value, *flags))

        ranked = search("delivery", "--archived", "--ranked")
        exact = search("delivery", "--archived")
        assert ranked["matched"] == len(TOPICS)
        assert exact["matched"] == len(TOPICS) * len(CHANGES)
        assert search("absentflag913", "--ranked")["matched"] == 0
        # Rewrite the original files to remove an obsolete term. A ranked
        # snapshot search must not silently reintroduce the retired text.
        for p in root.glob("*.jsonl"):
            p.write_text(p.read_text().splitlines()[-1] + "\n")
        assert cli("archive", "claude")["stored"] == len(TOPICS)
        assert search("correction", "--archived", "--ranked")["matched"] == 0
        assert search("correction", "--archived")["matched"] == 3 * len(TOPICS)
        assert cli("archive", "claude")["unchanged"] == len(TOPICS)
        print("scope n latest@1 latest@3")
        for scope, values in scores.items():
            print(scope, len(values), *(sum(v) for v in zip(*values)))
        print("snapshots", exact["matched"], "consolidated", ranked["matched"], "stale", 0)
        assert all(hit for values in scores.values() for hit, _ in values)

        # Repeat with every change in a separate thread. Look up the
        # original choice as well, so sorting by date alone cannot pass.
        separate = root.parent / "dispatch"
        separate.mkdir()
        scores = {"latest": [], "original": [], "value": []}
        for step, template in enumerate(CHANGES):
            for i, topic in enumerate(TOPICS):
                value = f"channel{i:02}{step}"
                with (separate / f"{topic}-{step}.jsonl").open("w") as f:
                    print(json.dumps({"type": "user", "cwd": "/dispatch",
                                      "timestamp": f"2026-01-0{step + 1}T00:00:00Z",
                                      "message": {"content": template.format(topic=topic, value=value)}}), file=f)
            for i, topic in enumerate(TOPICS):
                for test, query, expected in (
                    ("latest", f"{topic} delivery method", step),
                    ("original", f"original {topic} delivery method", 0),
                    ("value", f"{topic} delivery channel{i:02}0", 0),
                ):
                    report = search(query, "--ranked", "--project", "/dispatch", "--prompts")
                    assert report["scanned"] == (step + 1) * len(TOPICS)
                    ids = [r["id"] for r in report["results"]]
                    scores[test].append(ids[:1] == [f"{topic}-{expected}"])
        print("cross-thread n first")
        for test, values in scores.items():
            print(test, len(values), sum(values))
        assert all(all(values) for values in scores.values())


if __name__ == "__main__":
    main()
