# Session retrieval benchmarks

The retrieval runners use temporary local files and send no questions to a model.
They measure which evidence the CLI retrieves. The optional Claude and Codex runners call models.
We used these datasets during development. These scores are not blind estimates.

## Skill activation

We tested 14 requests about earlier work and eight controls from [activation.json](activation.json).
These include short questions, spelling errors, prior preferences and requests that only imply a need for history.
Controls include a product recall, a retrieval metric, a reminder and a question answered by a supplied log.

| Claude Sonnet 5.6, one turn per prompt | Used Anycontext for history | Used Anycontext on controls |
| --- | ---: | ---: |
| Installed 0.22.0 skills | 7/14 | 0/8 |
| With recall-history | 14/14 | 0/8 |

The runner counts a real `Skill` call to `recall-history` or `anycontext`.
The model could only select skills. We included Mnemonist, import-memory and rag as competing skills.
Model versions, tool permissions and other installed skills can change the results.

The following optional command uses your Claude account and may incur charges.
It sends synthetic prompts and skill metadata to Claude. Include only trusted skills.
Use `--case happened` for one prompt. Omit competitor arguments to test the bundled catalog alone.

```sh
python3 benchmarks/activation.py target/release/anycontext \
  --competitor ~/.agents/skills/mnemonist \
  --competitor ~/.agents/skills/import-memory \
  --competitor ~/.agents/skills/rag
```

### Installed Codex skills

The optional [Codex runner](codex_recall.py) uses an installed CLI, your skill catalog and your Codex account.
It sends synthetic prompts, skill instructions and retrieved fixture evidence to the model. It may incur charges.
It points session discovery at a temporary home. It disables memory reads, web search, subagents and file writes.
Run `python3 benchmarks/codex_recall.py --case happened` for one prompt. Omit `--case happened` to run all twelve.
Add `--split` to store the proposal, correction and an unanswered follow-up in three separate threads.
Use `--split --distractors --case remember` to add twelve newer threads where only the assistant mentions the rollout.
Run `python3 benchmarks/codex_recall.py --vocabulary` separately to test alternate wording with twenty competing discussions.
The runner checks that search can read both the user's choice and the assistant's reply before calling Codex.

In the initial ten history trials, Codex opened the skill, ran search, returned the fixture ID and answered with the corrected choice.
On a repeat of “what happened here?” it read the transcript directly and skipped the CLI.
Two unrelated controls triggered neither the skill nor the CLI.
The test checks actual command output and the corrected window and port. It does not grade the entire answer.
All prompts use the same fictional project, with session files outside the code directory.
In four separate trials with the transcript inside the project and access limited to project files,
Codex read the transcript directly. It recovered the choice but never invoked Anycontext.

### Host instructions

We tested the rule below in the host's global instructions. It describes when a task needs earlier evidence.
Example prompts stay in the evaluation fixtures. Neither the host nor the skill checks a list of phrases.
With the proposal and correction in separate threads, all ten history cases passed.
Both controls skipped the skill and search.
With twelve competing summaries, both `--case remember` and `--case recall` recovered the correction.
The fixed query `Candlewick rollout window port` returned only summaries in its first eight results.
The same query with `--prompts` ranked the correction first.
The CLI installs the skills. It does not modify host instructions to enforce this rule.

```md
## Recall earlier work

If the supplied material answers the question, use it without opening history.
When the answer depends on earlier conversations, load `recall-history` and run `anycontext session search` first.
This includes brief or indirect requests to recover past decisions, preferences, attempts or unfinished work.
Use the current project to resolve unclear references. Check the original messages and later corrections.
Respect the user's limits on sources. If the skill or CLI is unavailable, check permitted history and report the gap.
```

### Alternate wording

The two vocabulary questions say “command line” and “database”. The source says “CLI” and “DB”.
Twenty later comparisons repeat the expanded terms without recording a choice.
Both full questions and the project name alone missed the decision in the first eight sessions and sixteen root threads.
Searching for `Candlewick CLI DB` returned it first.

Before the retry guidance, Codex answered both questions correctly but neither search showed the source ID.
Both trials read transcript files directly. After the change, both first searches still missed.
One retry widened the prompt search. The other also used “CLI”.
Both returned the source ID through Anycontext and gave the right answer.
A second run with the revised guidance also passed both questions. Model behavior can vary.

## Corrections and archive consolidation

`python3 benchmarks/updates.py target/release/anycontext` appends four instructions for each of twelve topics.
After every round it writes a snapshot and searches live and archived sessions.
The latest choice ranked first in 48/48 live queries and 48/48 archived queries, both with and without `--prompts`.
These are the same 48 cases replayed in four modes.
Ranked search returned twelve current sessions from 48 snapshots. Literal search retained the older instructions.
After a rewrite removed an obsolete term, ranked search returned zero stale matches.
This exercise tests evidence selection after updates. It trains no model and creates no permanent summaries.

A second pass puts each choice in a new thread. It searches the same project after each change.
The first round has one choice per topic. The next three rounds each have at least one superseded choice.

| Expected first result in 48 searches | Before cross-thread ranking (726b027) | After |
| --- | ---: | ---: |
| Latest choice | 24 | 48 |
| Original choice | 36 | 48 |
| Specific earlier value | 48 | 48 |

Only close matches among the five highest-ranked sessions can move to first place.
The comparison uses dated user messages in the same project and working directory.
It excludes child sessions and prompts longer than 256 words from this comparison.
It uses the words around a matching topic to distinguish a short reference from a new statement.
Questions and bare references can still appear in the results. Their dates alone do not supersede a choice.
Short commands can be ambiguous. Check the actual message before relying on its position.
The original lexical score can still put any of these results first.

## Memory use with screenshots

Run `python3 benchmarks/media.py target/release/anycontext --images 128` separately for each release build.
The runner writes 128 synthetic image payloads and their duplicate tool metadata into one 256 MiB Claude transcript.
It checks that a caption near the end stays searchable at the same message index.
Each invocation reports the median of three runs and the maximum child-process resident memory.

| Local macOS run | Median search time | Peak memory |
| --- | ---: | ---: |
| Ranked search at fb08640 | 235 ms | 411.9 MiB |
| Streaming reader | 73 ms | 18.6 MiB |

These measurements depend on the machine and file cache. They exclude generating the test file.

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

Each of the 72 knowledge-update questions has two evidence sessions.
The `newest_gold@1` column counts how often the more recent source ranked first.
The reference BM25 scored 41/72. Ranked search improved from 40/72 at 726b027 to 55/72.
The most recent source is a measure of retrieval order. It does not always answer the question alone.

## Hugging Face recall-eval

We used [Funes Memory and English ShareGPT](https://huggingface.co/datasets/huggingface/recall-eval).
Only the data is needed. [Funes](https://github.com/huggingface/funes) and its storage engine are not dependencies.
The primary test makes one CLI call per unmodified question. We count up to eight sessions, with three matched messages per session.
A session succeeds if a returned message index matches a gold index in that session.
An excerpt can omit part of the answer. One result can contain three excerpts.
Compare only runs with the same grouping and budget.
The converter omits system messages and hidden reasoning. It maps tool calls and results to Claude blocks.
It preserves a map back to the original message indices.

| Set | First session | First five | First eight | Mean reciprocal rank |
| --- | ---: | ---: | ---: | ---: |
| Funes Memory | 95/240 | 138/240 | 145/240 | 0.4695 |
| ShareGPT English | 96/100 | 98/100 | 98/100 | 0.9700 |

For long coding sessions, try `--ranked --limit 8 --hits 6`.
With six excerpts per session, Funes Memory coverage rose from 145 to 182 of 240 questions.
Median JSON size increased from 12,485 to 20,472.5 characters.
The extra excerpts help when the right session ranks highly but the first three passages miss the evidence.

If the first search misses the original request, repeat it with `--ranked --prompts --limit 16 --hits 2`.
To measure this separately, pass `--hits 6 --prompt-pass` to the runner.
The runner makes both calls on every question. It counts each question once if either call finds a labeled message.

| Set | Six excerpts per session | Prompt search alone | Either search | Extra median JSON characters |
| --- | ---: | ---: | ---: | ---: |
| Funes Memory | 182/240 | 28/240 | 186/240 | 17,871 |
| ShareGPT English | 100/100 | 0/100 | 100/100 | 12,522 |

The extra search raised Funes decision coverage from 50/77 to 54/77. It retrieved no additional investigations or verdicts.
It increases the total retrieval budget. Keep the first search for assistant replies.

The literal baseline found zero labeled messages on both sets using the full question.
The main gap is finding the user's decision in a long coding session.
A short answer may share no words with the query. Ranked retrieval still needs lexical evidence.
It accepts up to 64 distinct content words. It handles simple plurals and some typing errors in long English words.
The same spelling variants can help rank a matching project folder. A folder name alone cannot create a hit.
Saved tool logs stay searchable. A match inside a marked tool call has less weight than a match in the surrounding reply.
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

The next pair uses the same saved Markdown chat in a 1220 × 360 terminal.

![Earlier CLI rejects history search](screenshots/history-before.png)

![Ranked search returns the saved decision](screenshots/history-after.png)

This pair shows the bundled skills in a clean installation at 1220 × 444.

![Earlier bootstrap installs two skills](screenshots/skills-before.png)

![Bootstrap also installs recall-history](screenshots/skills-after.png)

The next pair shows two separate threads about invoice alerts at 1080 × 440.
The earlier build at 726b027 preferred the exact wording of the old request.

![Earlier wording ranks first](screenshots/updates-before.png)

![The later correction ranks first and the original remains visible](screenshots/updates-after.png)
