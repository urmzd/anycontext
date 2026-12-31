# Session retrieval benchmarks

Both scripts run the release CLI against synthetic vendor files in a temporary home directory.
They send no questions to a model. They measure retrieval, not answer correctness or permanent learning.
We used these datasets during development. These scores are not blind estimates.

## LongMemEval-S

We used the [cleaned dataset](https://huggingface.co/datasets/xiaowu0162/longmemeval-cleaned).
Each question gets its own dated sessions. The CLI sees opaque IDs, roles and message contents only.
We excluded 30 abstention questions because this test measures positive evidence retrieval.
The literal baseline searches for the entire question. BM25 uses session-level term counts and length normalization in Python.

| Method | Any evidence at 1 | Any evidence at 5 | All evidence at 5 |
| --- | ---: | ---: | ---: |
| Literal, 3fa8bf7 | 1/470 | 1/470 | 0/470 |
| BM25 | 407/470 | 456/470 | 390/470 |
| Ranked | 426/470 | 461/470 | 412/470 |

| Question type | BM25 all at 5 | Ranked all at 5 |
| --- | ---: | ---: |
| Knowledge update | 68/72 | 71/72 |
| Multi-session | 77/121 | 91/121 |
| Temporal reasoning | 99/127 | 103/127 |
| Preference | 26/30 | 27/30 |
| Assistant fact | 56/56 | 56/56 |
| User fact | 64/64 | 64/64 |

## Hugging Face recall-eval

We used [Funes Memory and English ShareGPT](https://huggingface.co/datasets/huggingface/recall-eval).
Each unmodified question gets one CLI call. We count up to eight sessions, with three matched messages per session.
A session succeeds if a returned message index matches a gold index in that session.
An excerpt can omit part of the answer. One result can contain three excerpts.
Compare only runs with the same grouping and budget.
The converter omits system messages and hidden reasoning. It maps tool calls and results to Claude blocks.
It preserves a map back to the original message indices.

| Set | First session | First five | First eight | Mean reciprocal rank |
| --- | ---: | ---: | ---: | ---: |
| Funes Memory | 85/240 | 124/240 | 134/240 | 0.424 |
| ShareGPT English | 96/100 | 98/100 | 98/100 | 0.970 |

For long coding sessions, try `--ranked --limit 8 --hits 6`.
With six excerpts per session, Funes Memory coverage rose from 134 to 175 of 240 questions.
Median JSON size increased from 12,629 to 20,546 characters.
The extra excerpts help when the right session ranks highly but the first three passages miss the evidence.

The literal baseline found zero labeled messages on both sets using the full question.
The main gap is finding the user's decision in a long coding session.
A short answer may share no words with the query. Ranked retrieval still needs lexical evidence.
It accepts up to 64 distinct content words. It handles simple plurals and some typing errors in long English words.
Use literal search for punctuation, exact identifiers or historical snapshots.

## Reproduce

Use Python 3.10 or newer. Only the Parquet reader requires PyArrow.
Keep the datasets outside the repository. Each runner sets three Rayon threads.
CLI timing includes startup, discovery, search and JSON decoding. The in-process BM25 timing excludes CLI overhead.

```sh
cargo build --release --locked
bin="$PWD/target/release/anycontext"
data=$(mktemp -d)
hf=https://huggingface.co/datasets
curl -fLsS "$hf/xiaowu0162/longmemeval-cleaned/resolve/main/longmemeval_s_cleaned.json" -o "$data/long.json"
python3 benchmarks/recall.py "$data/long.json" "$bin" --baseline "$bin"
python3 -m venv "$data/env"
"$data/env/bin/python" -m pip install pyarrow
for file in funes-memory/traces.parquet funes-memory/questions.jsonl sharegpt/traces-en.parquet sharegpt/questions-en.jsonl; do
  curl -fLsS "$hf/huggingface/recall-eval/resolve/main/$file" -o "$data/${file##*/}"
done
for suffix in '' -en; do
  "$data/env/bin/python" benchmarks/recall_eval.py "$bin" "$data/traces$suffix.parquet" "$data/questions$suffix.jsonl" --hits 3
done
cargo test --locked ranked_
```

Pass a separately built binary from `3fa8bf7` to `--baseline` to reproduce the original literal comparison.
Use `--literal` with the second runner for phrase search.
Both runners accept `--limit` for a smoke test.

The integration tests cover corrected preferences, missing terms, scoped results, typo handling, and archive consolidation.
They verify that search preserves separate sources and leaves older snapshots available to literal queries.

## Terminal comparison

Both commands use the same synthetic Claude transcript and a 1080 × 360 terminal.

![Literal search finds no contiguous phrase](screenshots/before.png)

![Ranked search finds both terms in the same prompt](screenshots/after.png)

Both commands below use the same synthetic Codex transcript and the same terminal dimensions.
The first prompt appears in a response item without a separate user event.

![Missing prompt and rejected plural command](screenshots/prompts-before.png)

![Visible first prompt and root prompt search](screenshots/prompts-after.png)
