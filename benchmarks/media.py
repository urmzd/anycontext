"""Measure search latency and peak resident memory on a synthetic image-heavy transcript."""
import argparse
import json
import os
from pathlib import Path
import resource
import statistics
import subprocess
import sys
import tempfile
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--images", type=int, default=64, help="Number of 1 MiB image payloads")
    args = parser.parse_args()
    if args.images < 1:
        parser.error("--images must be positive")
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        path = home / ".claude/projects/demo/screenshots.jsonl"
        path.parent.mkdir(parents=True)
        # Both message.content and toolUseResult can carry the same bytes.
        # Use an opaque stand-in. No image decoding or source data is needed.
        image = {"type": "image", "source": {"type": "base64", "media_type": "image/png",
                                              "data": "A" * (1024 * 1024)}}
        event = {"type": "user", "toolUseResult": image, "message": {"content": [
            {"type": "tool_result", "content": [image, {"type": "text", "text": "View captured."}]}
        ]}}
        line = json.dumps(event)
        with path.open("w") as f:
            print(json.dumps({"type": "user", "message": {"content": "Check the render."}}), file=f)
            for _ in range(args.images):
                print(line, file=f)
            print(json.dumps({"type": "assistant", "message": {"content": [
                {"type": "text", "text": "The final preview shows saffron tiles."}]}}), file=f)
        elapsed = []
        for _ in range(3):
            start = time.perf_counter()
            run = subprocess.check_output(
                [args.binary.resolve(), "session", "search", "saffron tiles", "--ranked", "--format", "json"],
                cwd=home, env={"HOME": tmp, "RAYON_NUM_THREADS": "3", "PATH": os.defpath})
            elapsed.append(time.perf_counter() - start)
            result = json.loads(run)["results"][0]
            assert result["matches"][0]["index"] == args.images + 1
            assert "saffron tiles" in result["matches"][0]["excerpt"]
        peak = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        mib = peak / (1024**2 if sys.platform == "darwin" else 1024)
        print(f"{path.stat().st_size / 1024**2:.1f} MiB input, "
              f"{statistics.median(elapsed):.3f} s median, {mib:.1f} MiB peak RSS")


if __name__ == "__main__":
    main()
