---
name: anycontext
description: Manage skills, profiles, MCP servers and session handoffs across coding tools with Anycontext. Use for Anycontext commands, /anycontext migrate, AgentSpec removal, skill installation, missing links, integrity warnings and cross-tool resume. For questions about past work or decisions, use recall-history.
---

# anycontext

For "do you remember", "recall" or questions that depend on past work, start with `recall-history`.
If it is unavailable, use the session search commands below.

`anycontext` keeps one canonical copy of your agent resources in `~/.agents/` and
renders them into explicitly selected AI coding tools. Register a resource once,
then choose its destinations with `manage link` or `manage add --tools`.

Run `anycontext --help` for the command map, or `anycontext commands --format json`
for the full tree as machine-readable JSON.

## /anycontext migrate

Use this workflow when the user requests migration from AgentSpec. For a preview, report the plan after step 1.
This is a skill instruction. Do not invoke an `anycontext migrate` subcommand.

1. Inspect `type -a agentspec anycontext`, shell aliases, startup files and package ownership. Locate both config directories under the platform config root. Check `~/Library/Application Support` on macOS and `${XDG_CONFIG_HOME:-$HOME/.config}` on Linux. If both directories exist, stop and show conflicting files before merging anything.
2. Back up the config and affected skill copies outside the tool directories with private permissions. Record session counts and hashes under `~/.agents/sessions`. Preserve the shared store, including `agentspec-lock.yml`, which Anycontext still reads.
3. Verify `anycontext --version`. If missing, install Anycontext through the user's package manager first. Check that the executable works independently of the legacy binary.
4. Run `anycontext bootstrap` without force. It moves the old config when the new directory is absent and retires the bundled `agentspec-usage` skill. Preserve user-owned skills. Check for skipped copies and report backup paths.
5. Run `anycontext status --fast` and `anycontext session search --archived --format json`. Compare inventory and session files with step 2. Stop on missing data or an unusable replacement.
6. Update active AgentSpec invocations in the user's shell configuration at their source. Remove the old package through its owning package manager only if it owns no Anycontext files. For a verified compatibility symlink, unlink only the link. Move a verified standalone legacy executable to the private backup outside PATH. Leave unidentified files intact and report them.
7. Check a fresh shell. Verify that `anycontext --version` works and `command -v agentspec` finds nothing. Report any remaining aliases, old skills or installation paths. Never delete session history or rewrite archived transcripts.

## Output format

Human-readable by default. Every command takes the **global** `--format json`
flag. There is no per-command `--json` flag.

```sh
anycontext status --format json
anycontext mcp list --format json
```

Progress chatter goes to stderr; `--format json` writes exactly one JSON
document to stdout, so it is always safe to pipe into `jq`.

## The canonical store

| Path | Holds |
| --- | --- |
| `~/.agents/skills/<name>/` | skills |
| `~/.agents/agents/<name>.md` | sub-agents |
| `~/.agents/mcp/<name>.json` | MCP server definitions |
| `~/.agents/hooks/` | lifecycle hook scripts |
| `~/.agents/memories/`, `projects/`, `plans/`, `sessions/` | synced-in copies |
| `~/.agents/permissions.yml` | portable permission profile |
| `~/.agents/profiles.yml` | profiles: named groups of skills and agents |

Tools get real copies of the store version by default; `--symlink` opts into
relative symlinks for skills. Agents are always rendered copies. Adoption never modifies or deletes the original.

## Start here

```sh
anycontext sync --adopt      # discover → adopt → repair selected links → verify
anycontext status            # what is managed, what is not
anycontext                   # interactive TUI
```

`sync` is the default entry point. It adopts untracked resources, re-copies
`local`-sourced ones from their origin, repairs tracked links without enabling resources in additional tools,
adopts MCP servers found in tool configs (a project `.mcp.json` stays project scoped),
refreshes tool copies that are behind the store, and reports integrity issues.

An integrity issue always needs a decision. Ordinary change does not raise one: `sync`
follows edits to project files and memories and updates made to the store by a dotfile
manager. What is left is one of three things:

| Issue | Fix |
|---|---|
| `is missing from the store` | `anycontext prune -y` drops the record and its dangling links |
| `has been modified outside anycontext` (a git or local resource) | `manage update <name>` to restore it, or `manage verify --accept --name <name>` to keep it |
| `(copy in <tool>) differs from the store` (edited in the tool directory) | move the edit into the store, or `manage verify --repair --name <name>` to rewrite the copy (the old copy is backed up) |

Edit a skill in the store or its origin, never in a tool directory.

## Skills and agents

```sh
anycontext manage add owner/repo --all-tools        # from GitHub
anycontext manage add ./my-skill --all-tools        # from a local path
anycontext manage add owner/repo#branch@subdir      # branch and subpath
anycontext manage transfer <name|path> --to <project>  # copy into a project (store or another project)
anycontext manage transfer <name> --to <project> --move  # demote from global to one project
anycontext manage transfer <name> --to . --from claude-code --tools codex  # tool to tool, same project
anycontext manage list                              # what is managed
anycontext manage link <name> <tool-slug>           # link one resource to one tool
anycontext manage verify                            # what needs a person; --repair rewrites edited copies
anycontext manage create <name> --kind skill        # scaffold from template
anycontext prune -y                                 # drop broken links
```

Kind is auto-detected; pass `--kind` only to override.

## Profiles: unload skills you are not using

A tool lists every linked skill at the start of every session, so each one costs
context whether or not it is used. A profile groups skills and agents by the
kind of work they serve. Turning it off removes their links from every tool. The
store keeps them, and turning it on restores the same links.

```sh
anycontext profile list                              # state and member counts
anycontext profile show <name>                       # members and where each is linked
anycontext profile create web style-brand ai-elements --description "Websites and UI"
anycontext profile off web                           # unload from every tool
anycontext profile on web                            # load again, same links as before
anycontext profile add web <name>                    # skill:<name> or agent:<name> when a name is both
```

- A resource in no profile is always linked. One in several profiles stays linked
  while any of them is on.
- **A skill you need is not available?** Run `anycontext profile list`. If its profile
  is off, `anycontext profile on <name>` brings it back. Turn it off again when the
  work is done if it was off before.
- Do not turn a profile off to work around a problem with one skill. Ask first: the
  user chose what loads.
- `enabled: false` in `~/.agents/profiles.yml` is the default for every machine;
  `profile on` and `profile off` record this machine's own choice.

## MCP servers

One definition, every tool, whatever dialect that tool speaks — `mcpServers`
JSON, Amp's `amp.mcpServers` key, Codex's `[mcp_servers.<name>]` TOML tables, or
OpenCode's `mcp` key. anycontext translates on write.

```sh
anycontext mcp add sr --command sr --args "mcp serve"      # stdio server
anycontext mcp add api --url https://mcp.example/sse --type http
anycontext mcp add sr --command sr --tool github-copilot   # one tool only
anycontext mcp list                                         # store + per-tool state
anycontext mcp doctor                                       # every target, path, dialect
anycontext mcp adopt                                        # pull tool-native servers into the store
anycontext mcp adopt --project <dir> --name <server>        # promote a project server to every tool
anycontext mcp sync                                         # push the store to every tool
anycontext mcp unlink sr --tool cursor                      # remove from one tool
anycontext mcp remove sr                                    # remove everywhere
```

`mcp doctor` is the first thing to run when a server is not showing up: it lists
every MCP-capable tool, whether it is installed, its config path, and its dialect.

## Resume by ID

Use `anycontext session resume <target> <id> --dry-run` to inspect context before sending it.
Use `--source <tool>` for duplicate IDs. Use `--source <tool> --snapshot` with a snapshot key for an exact revision.
Run without preview flags only when the user wants to launch the destination.
A portable resume sends a brief to the destination provider. It starts a new conversation.
In Bash or Zsh, `eval "$(anycontext session shell)"` enables `<target> resume <id>` for that shell.

## Finding past sessions

`session search` scans transcripts from Claude Code, Codex, GitHub Copilot, and
Gemini CLI. Filter before you read.

For a topic or a question, start with `--ranked`. The results can match only some query words.
Read the excerpts and verify the source before inferring a preference or decision.
For the user's wording, add `--prompts`. This excludes child agents and known context wrappers.
For answers, leave the role open. Use `--role user` when child agents also matter.
For decisions buried in long threads, use `--limit 8 --hits 6` and inspect the matched turns.
If you still lack the original request, repeat the ranked search with `--prompts --limit 16 --hits 2`.
If results repeat, keep the project name and try a synonym or abbreviation. Keep each `id` with its `first_prompt` and `matches`.
The scan limit defaults to the larger of 500 and `--limit`. An explicit `--scan` takes priority.
If `truncated` is true, check the limit and scan budget before reporting a miss.
Use `--scan all` with ranked queries to include older threads.
Use `--limit all --hits all` for all matching messages. Narrow the dates before adding `--full`.
Use `--since all` to omit a lower time bound.
Use literal search for an exact phrase or an older revision of an archived session.

```sh
# When you remember the topic but not the words
anycontext session search "why did we change the rollout policy" --ranked --limit 8 --hits 6 --format json

# What did I ask about rate limiting, in my own words only?
anycontext session search "rate limit" --prompts

# All prompt text from the last week
anycontext session search --prompts --since 7d --limit all --hits all --full --format json

# Last week's Copilot work in one repo, as JSON
anycontext session search --source copilot --project anycontext --since 7d --format json

# Sessions that ran a specific tool, or touched a specific file
anycontext session search --tool-used Bash --limit 50
anycontext session search "panic" --file src/mcp/mod.rs

# Regex, more hits per session, wider excerpts
anycontext session search "cargo\s+build" --regex --hits 10 --context 400
```

| Flag | Effect |
| --- | --- |
| `--prompts` | root user text, with an optional query. Cannot combine with `--role` |
| `--role user\|assistant\|system\|tool` | only match messages from these roles (`human` aliases `user`) |
| `--source claude\|codex\|copilot\|gemini` | restrict to one tool, repeatable |
| `--project <substr>` | match project name or cwd |
| `--file <substr>` | session touched a matching path |
| `--tool-used <name>` | session called that tool |
| `--since` / `--until` | `2026-01-31`, RFC 3339, or a relative age like `7d`, `24h` |
| `--limit` / `--hits` / `--context` | sessions returned, matches per session, excerpt width |
| `--ranked` | score sessions before applying `--limit`, incompatible with `--regex` |
| `--regex`, `--case-sensitive`, `--full` | pattern mode, exact case, whole matched messages |

List JSON is an array with `tool_slug`. Search JSON uses `results[].tool` and `results[].matches`.
Each search result contains an `export_command`. Verify the tool and ID before running it.

```sh
anycontext session search "flaky test" --role user --format json \
  | jq -r '.results[0].export_command // empty'
```

Other session verbs:

```sh
anycontext session archive                    # Save local JSON snapshots for all four tools
anycontext session archive codex              # Include compressed Codex transcripts
anycontext session search --archived "slack" --role user --format json
anycontext session search --history "rollout policy" --ranked --scan all --format json  # Saved Markdown chats
anycontext session import claude /path/to/session.json.zst  # Render a brief Markdown handoff
anycontext session list                    # newest sessions across all sources
anycontext session list claude --limit all
anycontext session find                    # interactive fuzzy picker
anycontext session export claude --last -o handoff.md
anycontext session export claude --last -o session.json.zst
anycontext session sync claude codex --last # portable handoff staged for another tool
```

For importable JSON, select a `.json` or `.json.zst` output file.
Both include full tool inputs and outputs. Keep them private.
Other filenames produce Markdown. With an output file, `--format json` prints a receipt.

## Usage statistics

`usage` answers "what did my agents cost, and what did they actually use?"
It reads every tool's transcripts and splits tokens and estimated cost by tool,
model, effort, project, and day. It counts calls per skill, subagent, MCP
server, tool, and slash command, and lists managed skills no session called.

```sh
anycontext usage                                # last 30 days, every tool
anycontext usage --since 7d --source claude
anycontext usage --project anycontext --format json
anycontext usage --since all --top 0            # all time, every row
```

Cost is an estimate at API list prices. Claude and OpenAI prices are built in. Add other
models to `~/.agents/pricing.yml` (USD per million tokens, keyed by model id
prefix), or their requests show as unpriced.

## Scaffold project guidance

Run `anycontext project init --dry-run --format json` in the project root.
Review existing instructions, the linked repository files and recent commits. For an unresolved decision, add `--sessions "topic"` to search local user messages.
Check the referenced messages against tests and accepted decisions. Omit private details and transcript text from documentation.

Run `anycontext project init` to create missing files. Apply suggested links to existing AGENTS.md without replacing prior instructions.
Record goals and boundaries in PRODUCT.md, interaction and recovery in DESIGN.md, and ownership and checks in ARCHITECTURE.md.
Replace the questions with supported decisions, remove draft notices and run `anycontext project check`.
Review factual drift separately. Keep uncertain claims out of the guides.

## Everything else

```sh
anycontext project sync                 # AGENTS.md / CLAUDE.md / llms.txt into the store
anycontext manage memory --pull         # pull tool memories into ~/.agents/memories
anycontext permissions init && anycontext permissions sync
anycontext hooks add ./on-stop.sh && anycontext hooks link on-stop.sh --all-tools
anycontext plugins export
anycontext worktree create <name>       # <repo>/.worktrees/<name>
anycontext fleet doctor                 # multi-agent fleet backend check
```

## Gotchas

- `--format json` is global and must be accepted anywhere, but only commands that
  produce data emit JSON; action commands report progress on stderr.
- `manage add` skips a name that already exists — first installed wins. Remove it
  first to replace it.
- A tool counts as installed when any of its config directories exists. Run
  `anycontext mcp doctor` to see what anycontext thinks is present.
- Adoption is non-destructive: originals are never edited or deleted, and a
  definition already in the store wins over a tool-native or project one.
- The inventory is `config.yml` in the OS config directory:
  `~/Library/Application Support/anycontext/` on macOS, `~/.config/anycontext/` on Linux.
  Read state with `anycontext status --format json` instead of parsing that file.
- When a dotfile manager deploys `~/.agents/`, register resources from the deployed
  tree (`manage add ~/.agents/skills/<name>`), never from the manager's source
  directory, and edit the skill in that source. `sync` then follows the change.
- Before scripting against `--format json`, print one document and read its keys.
  Do not guess field names.
