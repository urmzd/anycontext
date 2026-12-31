"""Map Hugging Face recall-eval traces to temporary Claude sessions and score CLI hits."""
import argparse
import collections
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time

import pyarrow.parquet as pq


def prepare(root, traces):
    root.mkdir(parents=True)
    table = pq.read_table(traces, columns=["session_id", "messages"])
    positions = {}
    for i, row in enumerate(table.to_pylist()):
        indices = []
        positions[str(i)] = (row["session_id"], indices)
        with (root / f"{i}.jsonl").open("w") as f:
            for index, raw in enumerate(row["messages"]):
                turn = json.loads(raw) if isinstance(raw, str) else raw
                role = turn["role"]
                if role == "system":
                    continue
                text = turn.get("content") or ""
                blocks = []
                if role == "tool":
                    blocks.append({"type": "tool_result", "content": text})
                    role = "user"
                elif text:
                    blocks.append({"type": "text", "text": text})
                for call in turn.get("tool_calls") or []:
                    blocks.append({"type": "tool_use", "input": call,
                                   "name": call.get("function", {}).get("name", "tool")})
                if blocks:
                    indices.append(index)
                    print(json.dumps({"type": role, "cwd": "/eval",
                                      "timestamp": "2026-01-01T00:00:00Z",
                                      "message": {"content": blocks}}, ensure_ascii=False), file=f)
    return positions


def retrieve(command, row, positions, env, home):
    start = time.perf_counter()
    output = subprocess.check_output([*command, "--", row["question"]], env=env, cwd=home)
    report = json.loads(output)
    elapsed = (time.perf_counter() - start) * 1000
    assert report["candidates"] == len(positions)
    gold = {(g["session_id"], g["message"]) for g in row["gold"]}
    for i, result in enumerate(report["results"], 1):
        session, indices = positions[result["id"]]
        assert len(indices) == result["message_count"]
        if any((session, indices[m["index"]]) in gold for m in result["matches"]):
            return i, len(output.decode()), elapsed
    return 0, len(output.decode()), elapsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("traces", type=Path)
    parser.add_argument("questions", type=Path)
    parser.add_argument("--hits", type=int, default=1)
    parser.add_argument("--literal", action="store_true")
    parser.add_argument("--prompt-pass", action="store_true",
                        help="Also score a second ranked search across 16 root sessions, two prompts each.")
    parser.add_argument("--limit", type=int)
    args = parser.parse_args()
    if args.literal and args.prompt_pass:
        parser.error("--prompt-pass requires ranked search")
    stats = collections.defaultdict(list)
    extra = collections.defaultdict(list)
    with tempfile.TemporaryDirectory() as home:
        positions = prepare(Path(home) / ".claude/projects/eval", args.traces)
        env = {"HOME": home, "RAYON_NUM_THREADS": "3", "PATH": os.defpath}
        command = [args.binary.resolve(), "session", "search", "--source", "claude",
                   "--format", "json", "--scan", str(len(positions))]
        if not args.literal:
            command.append("--ranked")
        primary = [*command, "--limit", "8", "--hits", str(args.hits)]
        prompts = [*command, "--prompts", "--limit", "16", "--hits", "2"]
        for line in args.questions.read_text().splitlines()[:args.limit]:
            row = json.loads(line)
            first = retrieve(primary, row, positions, env, home)
            # Run both on every question. No gold labels guide the second call.
            second = retrieve(prompts, row, positions, env, home) if args.prompt_pass else None
            for kind in ("overall", row["kind"]):
                stats[kind].append(first)
                if second:
                    extra[kind].append((bool(first[0] or second[0]), bool(second[0]),
                                        second[1], second[2]))
    print("kind n hit@1 hit@5 found@8 MRR median_chars median_ms")
    for kind, values in sorted(stats.items()):
        ranks, chars, ms = zip(*values)
        print(kind, len(values), *(sum(0 < r <= k for r in ranks) for k in (1, 5, 8)),
              round(statistics.mean(1/r if r else 0 for r in ranks), 4),
              statistics.median(chars), round(statistics.median(ms), 2))
    if extra:
        print("kind n either_pass prompts_alone extra_median_chars extra_median_ms")
        for kind, values in sorted(extra.items()):
            either, prompts_only, chars, ms = zip(*values)
            print(kind, len(values), sum(either), sum(prompts_only),
                  statistics.median(chars), round(statistics.median(ms), 2))


if __name__ == "__main__":
    main()
