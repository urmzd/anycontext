"""Run LongMemEval-S through the built CLI. No network, models or vendor accounts."""
import argparse
from collections import Counter, defaultdict
from datetime import datetime
import json
import math
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile
import time


def bm25(question, sessions):
    """Independent session-level BM25 reference, k1=1.2, b=0.75."""
    def tokens(text):
        return re.findall(r"\w+", text.lower())

    docs = [Counter(tokens(" ".join(t["content"] for t in s))) for s in sessions]
    lengths = [sum(doc.values()) for doc in docs]
    avg = statistics.mean(lengths) or 1
    terms = set(tokens(question))
    idf = {t: math.log((len(docs) + 1) / (0.5 + sum(t in d for d in docs)))
           for t in terms}
    scores = [sum(idf[t] * d[t] * 2.2 / (d[t] + 1.2 * (0.25 + 0.75 * n / avg))
                  for t in terms) for d, n in zip(docs, lengths)]
    return sorted((i for i, s in enumerate(scores) if s), key=scores.__getitem__, reverse=True)


def run(row, modes):
    sessions = row["haystack_sessions"]
    query = row["question"]
    with tempfile.TemporaryDirectory() as home:
        root = Path(home) / ".claude/projects/eval"
        root.mkdir(parents=True)
        for i, (session, date) in enumerate(zip(sessions, row["haystack_dates"], strict=True)):
            stamp = datetime.strptime(date, "%Y/%m/%d (%a) %H:%M").isoformat() + "Z"
            with (root / f"{i}.jsonl").open("w") as f:
                for turn in session:
                    # Opaque IDs. Never pass answer text, evidence labels or dataset IDs.
                    block = {"type": "text", "text": turn["content"]}
                    print(json.dumps({"type": turn["role"], "timestamp": stamp, "cwd": "/eval",
                                      "message": {"content": [block]}}, ensure_ascii=False), file=f)
        for name, command in modes.items():
            start = time.perf_counter()
            if command:
                env = {"HOME": home, "RAYON_NUM_THREADS": "3", "PATH": os.defpath}
                result = json.loads(subprocess.check_output(
                    [*command, "--source", "claude", "--scan", str(len(sessions)),
                     "--format", "json", "--", query], env=env, cwd=home))
                assert result["candidates"] == len(sessions) and not result["truncated"]
                hits = [int(r["id"]) for r in result["results"]]
            else:
                hits = bm25(query, sessions)
            elapsed = time.perf_counter() - start
            gold = set(row["answer_session_ids"])
            ids = row["haystack_session_ids"]
            assert gold and gold <= set(ids)
            top = [ids[i] for i in hits[:5]]
            # Chronology is scored after retrieval. A gold update pair can
            # contain the superseded answer as well as the current one.
            latest = None
            if row["question_type"] == "knowledge-update":
                dates = dict(zip(ids, row["haystack_dates"], strict=True))
                newest = max(dates[s] for s in gold)
                latest = int(bool(top) and top[0] in gold and dates[top[0]] == newest)
            yield name, (int(bool(top) and top[0] in gold), int(bool(gold.intersection(top))),
                         int(gold.issubset(top)), elapsed * 1000, latest)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dataset", type=Path)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--limit", type=int)
    args = parser.parse_args()
    modes = {"BM25": None, "ranked": [args.binary.resolve(), "session", "search", "--ranked"]}
    if args.baseline:
        modes["literal"] = [args.baseline.resolve(), "session", "search"]
    results = defaultdict(list)
    for row in json.loads(args.dataset.read_text())[:args.limit]:
        # Abstention measures answer generation, not positive evidence retrieval.
        if row["question_id"].endswith("_abs"):
            continue
        for mode, stats in run(row, modes):
            for group in (row["question_type"], "overall"):
                results[group, mode].append(stats)
    print("group mode n any@1 any@5 all@5 median_ms newest_gold@1")
    for (group, mode), rows in sorted(results.items()):
        a, b, c, ms, latest = zip(*rows)
        print(group, mode, len(rows), *(round(statistics.mean(x), 4) for x in (a, b, c)),
              round(statistics.median(ms), 2),
              sum(latest) if group == "knowledge-update" else "-")


if __name__ == "__main__":
    main()
