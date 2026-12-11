# Onboarding internals

This page describes how onboarding turns repos and session logs into proposals: the scopes, the sources, the chunks and their cache, the MCP tools an agent drives, and the built-in driver that runs the same flow against an `[llm]` endpoint. The README covers how to start it; [config.md](config.md) covers the settings.

> [!NOTE]
> Onboarding never writes a note. Every draft goes through `propose` into `inbox/`, and only `fbrain review` applies it.
> Evidence: `src/onboard/draft.md:38-42`; `src/mcp.rs:367-372` `Tools`; `src/onboard/driver.rs:242-247` `interview`

## Two ways to run it

Both paths share the source collection, the chunking, the summary cache, the drafting instructions and the `search`, `get` and `propose` logic. They differ in who holds the model.
Evidence: `src/mcp.rs:364-385` `Fbrain`; `src/onboard/driver.rs:369-429` `run_scope`; `src/onboard/session.rs:31-43` `builtin_chunk_tokens`; `src/onboard/llm.rs:150-203` `Llm::from_config`; `src/cli.rs:850-866`; `src/cli.rs:918-934`

| | MCP tools | Built-in driver |
|---|---|---|
| Started by | an agent calling `onboard`, or the `onboard` and `review` prompts | `fbrain onboard` or `fbrain interview` with an `[llm]` table |
| Model | the agent's own | the `[llm]` provider (`openai` or `anthropic`) |
| Consent | the agent shows the source list and passes `consent` | a numbered list on stderr for a remote endpoint; none for a local one |
| Chunk size | 8000 tokens | `[llm].chunk_tokens`, else 3000 for a local endpoint, else 8000 |
| Summaries | the agent sends each one with `onboard_summary` | one completion per chunk, then a reduce step if they are too long |

One scope runs these steps on either path.
Evidence: `src/mcp.rs:877-946` `do_onboard`; `src/onboard/driver.rs:373-429` `run_scope`

```mermaid
flowchart TD
    A[collect sources for a scope] --> B[note_cuts: mark items too long for a chunk]
    B --> C{consent}
    C -->|allowed ids| D[chunks]
    D --> E{summary cached?}
    E -->|yes| G[summaries]
    E -->|no| F[model summarises chunk] --> H[cache.put] --> G
    G --> I[done reply: summaries, existing notes, paths, DRAFT instructions]
    I --> J[model drafts and interviews the owner]
    J --> K[propose -> inbox/]
    K --> L[fbrain review applies it]
```

Without an `[llm]` table and without `--answers`, `fbrain onboard` and `fbrain interview` print how to start from an agent or how to add `[llm]`, and exit with an error. `--answers FILE` and `--print-questions` still run the older question set with no model.
Evidence: `src/cli.rs:474-481` `no_model_message`; `src/cli.rs:850-866`; `src/cli.rs:918-934`

## Scopes

A run is about one scope. `me` and `review` are reserved names; any other name is a project and must pass the project name check.
Evidence: `src/onboard/mod.rs:20-40` `Scope::parse`

Each scope reads different sources and drafts different notes.
Evidence: `src/onboard/sources.rs:160-174` `project_sources`; `src/onboard/sources.rs:176-215` `review_sources`; `src/onboard/sources.rs:217-238` `collect`; `src/onboard/session.rs:188-251` `done_reply`

| Scope | Sources | Notes it drafts or reads |
|---|---|---|
| `me` | session messages from every folder, then docs, git and GitHub of every mapped project | `ME.md`, `me/Patterns.md`, paths under `me/` |
| project | docs, git, its own sessions, then GitHub of one repo | `projects/<p>/BRIEF.md`, paths under `decisions/` and `work-log/` |
| `review` | git, sessions and GitHub of each mapped project that has a review item, only from the earliest date its review notes last changed; no docs | the notes named by the review items |

The built-in `onboard` command runs `me` first, with the sources of the repos passed by `--repo` added, then one project scope per repo. It checks every repo against the project map before the `me` scope sends anything, and refuses a repo that another project already maps.
Evidence: `src/onboard/driver.rs:359-367` `check_mapped`; `src/onboard/driver.rs:384-396` `run_scope`; `src/onboard/driver.rs:431-481` `onboard_scopes`

## Sources

Each source has an id (`docs:<p>`, `git:<p>`, `sessions:<p>` or `sessions:all`, `github:<p>`), a label with counts, and items. An item carries a date (`YYYY-MM-DD` or empty), a ref and redacted text.
Evidence: `src/onboard/sources.rs:18-47` `Source`; `src/onboard/sources.rs:104-109`; `src/onboard/sources.rs:152-157`

- Docs: The README, the markdown files under `docs/` in sorted order, and the agent context files. Each file is cut to 20,000 characters. A path that is a symlink, or that resolves outside the repo, is skipped.
  Evidence: `src/onboard/sources.rs:11-14` `DOC_CHARS`; `src/onboard/sources.rs:49-110` `docs`
- Git: One item per commit, oldest first: subject, body and up to 50 touched paths, no diffs. The ref is `commit <short hash>`.
  Evidence: `src/onboard/sources.rs:15-16` `FILES_MAX`; `src/onboard/sources.rs:112-158` `git_log`
- GitHub: Pull requests, then issues, through `gh pr list` and `gh issue list` with `--state all --limit 1000`. Each call has a 20 second timeout. When `gh` is missing, not logged in or fails, the source has no items and its label says why. A list of exactly 1000 is labelled as capped.
  Evidence: `src/onboard/github.rs:10-12` `LIMIT`; `src/onboard/github.rs:49-91` `gh`; `src/onboard/github.rs:116-162` `source`
- Sessions: The owner's own messages from Claude Code logs under `projects/` beside the Claude Code settings file, and from Codex logs under `sessions/` beside the Codex hooks file. Claude Code lines flagged as meta, sidechain, compact summary or transcript-only are dropped, as are messages that are not plain text. Any message starting with `<` is dropped, and so is a Codex message starting with `# AGENTS.md`. Unreadable lines and files are counted in the label, never an error.
  Evidence: `src/onboard/sessions.rs:133-151` `lines`; `src/onboard/sessions.rs:166-210` `claude_text`; `src/onboard/sessions.rs:212-251` `read_claude`; `src/onboard/sessions.rs:252-316` `source`
- Session scope: For a project, a session counts when its working directory is the repo, one of its git worktrees, or a sibling folder that is a worktree of it. A sibling folder that no longer exists counts when its name is the repo name followed by `-`, `_` or `.`.
  Evidence: `src/onboard/sessions.rs:12-86` `Scope`

> [!WARNING]
> The sibling-name rule can pull in sessions from a deleted, unrelated folder named like `<repo>-site`. The code marks this as a known shortcut.
> Evidence: `src/onboard/sessions.rs:46-63` `Scope::sibling`

## Redaction

Every item's text goes through `redact` before it is used. It replaces tokens that start with `sk-ant-`, `sk-`, `ghp_`, `gho_`, `github_pat_`, `xoxa-`, `xoxb-` or `xoxp-` followed by at least 16 word characters, AWS key ids (`AKIA` plus 16 upper-case letters or digits), private key blocks, and the value after `password`, `secret`, `token` or `api_key` followed by `=` or `:`. It works by pattern and does not promise to catch every secret.
Evidence: `src/onboard/redact.rs:1-110` `redact`

The built-in driver also scrubs provider error bodies before it prints them: its own key first, then `redact`, then 300 characters.
Evidence: `src/onboard/llm.rs:270-278` `Llm::scrub`

## Chunks and the summary cache

`chunks` packs each source's items whole into chunks of at most `chunk_tokens * 4` characters. An item longer than that becomes its own chunk, cut and marked `[truncated]`, and `note_cuts` adds the count of such items to the source label before consent. GitHub and session items are sorted by date and ref first, so a new item lands in the last chunk and the cached summaries before it stay valid.
Evidence: `src/onboard/chunk.rs:21-102` `chunks`

Summaries are cached in `<cache dir>/onboard`, one JSON file per chunk. The key is the SHA-256 of the chunk text, the model label and the summarise instructions, so a change in any of them misses the cache. The folder is created with mode 0700 on Unix, files are written through a temp file and a rename, and a blank cached summary counts as a miss.
Evidence: `src/onboard/chunk.rs:104-159` `Cache`

> [!NOTE]
> The model label differs by path: the MCP path uses the client name the agent reports, and the built-in driver uses `<provider>:<model>`. The two paths do not share cached summaries.
> Evidence: `src/mcp.rs:455-467` `onboard`; `src/onboard/llm.rs:204-212` `Llm::label`

## The MCP tools

The `fbrain mcp` server adds three tools and two prompts. The prompts `onboard` (with an optional `scope`, default `me`) and `review` each send one user message telling the agent to call the `onboard` tool; a project scope also asks for `repo` set to the working directory.
Evidence: `src/mcp.rs:452-491`; `src/mcp.rs:509-538` `onboard_message`

An agent drives a run with these calls.
Evidence: `src/mcp.rs:817-946`

```mermaid
sequenceDiagram
    participant A as Agent
    participant F as fbrain mcp
    A->>F: onboard(scope, repo?)
    F-->>A: sources with ids, sizes and item counts, next steps
    Note over A: shows the list to the owner,<br/>sessions off unless turned on
    A->>F: onboard(scope, repo?, consent=[ids])
    F-->>A: cursor, first uncached chunk, SUMMARISE instructions
    loop each uncached chunk
        A->>F: onboard_summary(cursor, summary)
        F-->>A: next chunk, or the done reply
    end
    A->>F: onboard_page(2..pages)
    F-->>A: more summaries
    A->>F: propose(...) per draft
```

- `onboard` without `consent` collects the sources afresh and returns each one's id, kind, label, bytes and item count, with instructions to show them to the owner and keep every `sessions:*` source off unless the owner turns it on. For `review` the reply also holds the review items.
  Evidence: `src/mcp.rs:895-946` `do_onboard`
- `onboard` with `consent` reuses the list it just returned for the same scope and repo, rejects an unknown id, chunks the allowed sources and starts a session at the first chunk with no cached summary. A new session replaces the connection's previous one. A project `repo` that another project already maps is refused.
  Evidence: `src/mcp.rs:877-926` `do_onboard`; `src/onboard/session.rs:59-90` `Session::start`; `src/onboard/session.rs:139-145` `check_consent`
- `onboard_summary` takes the cursor from the last reply and a summary of at most 16,000 characters; a blank summary is refused. The cursor is a random nonce plus the chunk position, so a stale cursor fails with `unknown cursor; call onboard again`.
  Evidence: `src/mcp.rs:48` `MAX_SUMMARY`; `src/mcp.rs:864-875` `do_onboard_summary`; `src/onboard/session.rs:92-120` `Session::answer`
- The done reply holds page 1 of the summaries, the bodies of the scope's existing notes, the paths of related notes, the repo and the drafting instructions. A note that `search::expose` hides from MCP (a private note, or one that cannot be read) is left out, and so are review items on such notes. Summaries are split into pages of at most 80,000 characters, and page 1 has less room by the size of the notes and instructions.
  Evidence: `src/mcp.rs:817-844` `onboard_reply`; `src/onboard/session.rs:154-251` `pages`
- `onboard_page` returns page 2 or later of the current session's summaries.
  Evidence: `src/mcp.rs:846-862` `do_onboard_page`

A BRIEF proposed (`add` or `update` on `projects/<p>/BRIEF.md`) during a project session carries a `map_repo` field with the session's repo. When the owner approves it, review maps that repo to the project.
Evidence: `src/mcp.rs:797-813` `with_map_repo`; `src/review.rs:155-170` `map_repo_config`

## The built-in driver

`run_scope` collects, asks for consent, chunks, summarises, reduces and then interviews, once per scope.
Evidence: `src/onboard/driver.rs:369-429` `run_scope`

1. Consent: A local endpoint gets every source and `brain:notes` without a prompt. A remote one prints the list with sizes on stderr, session sources and `brain:notes` unticked. The owner toggles rows by number, sends with Enter, or stops with `q`. A review against a remote endpoint stops before any request unless `brain:notes` is ticked.
   Evidence: `src/onboard/driver.rs:71-121` `consent`; `src/onboard/driver.rs:400-407` `run_scope`
2. Map: One plain completion per uncached chunk with the summarise instructions. An empty reply is retried once; two empty replies stop the run with the count of cached chunks, so a rerun continues.
   Evidence: `src/onboard/driver.rs:123-170` `map_step`
3. Reduce: When the summaries total more than 24,000 characters (local) or 160,000 (remote), they are summarised again in groups that fit one chunk, until they fit or no group would hold two of them.
   Evidence: `src/onboard/driver.rs:172-229` `reduce`
4. Interview: The system prompt is the drafting instructions plus the done reply. Without `brain:notes` the reply loses `notes` and `paths`, and the model gets only the `propose` tool. Proposals are filed with `by` set to `onboard:<model>`.
   Evidence: `src/onboard/driver.rs:408-428` `run_scope`; `src/onboard/driver.rs:248-273` `interview`; `src/mcp.rs:744-795` `Tools::call`

The interview loop has these caps.
Evidence: `src/onboard/driver.rs:231-240` `MAX_TURNS`; `src/onboard/driver.rs:274-357` `interview`

| Limit | Value | What happens |
|---|---|---|
| Model turns in one scope | 200 | the scope ends, the next one starts |
| Tool calls in one reply | 20 | the rest get an error result |
| Tool calls in one scope | 300 | the run stops |
| Proposals in one run | 50 | the run stops |
| Turns in a row with only tool calls | 10 | the owner is asked: Enter continues, `/next` moves on, `/done` stops |

At an answer prompt, `/next` ends the current scope and `/done`, end of input or Ctrl-C ends the run. A line ending in `\` continues on the next line. `fbrain onboard` prints `proposals made: <n>; run fbrain review` before it returns, also after an error.
Evidence: `src/onboard/driver.rs:24-65` `Input`; `src/onboard/driver.rs:337-354` `interview`; `src/onboard/driver.rs:483-495` `onboard`

### Endpoints and keys

`base_url` must be an `http` or `https` URL with a host and no user info, query or fragment. Plain `http` is allowed only for `localhost`, `127.0.0.1` or `::1`. A remote endpoint needs a key from `api_key_env` (which wins when both are set) or `api_key`. Errors show only the origin of `base_url`, never its path.
Evidence: `src/onboard/llm.rs:80-127` `parse_base`; `src/onboard/llm.rs:150-203` `Llm::from_config`

The user config error messages give a line and column but never quote the line, since the file may hold a key. Rewriting the user config (`init`, `doctor --fix`) keeps `[llm]`, comments and the file mode.
Evidence: `src/config.rs:393-426` `bad_config`; `src/config.rs:299-327` `UserConfig::save`; `src/config.rs:373-392` `write_like`

## Instructions sent to the model

Two prompt files are compiled into the binary. `summarise.md` asks for a short list of decisions, conventions, corrections and status changes in one chunk, each ending with its source ref. `draft.md` lists the notes to draft per scope, says to keep refs and existing lines, to ask the owner only about gaps and contradictions one question at a time, to call `propose` once per note, and how to handle review items.
Evidence: `src/onboard/chunk.rs:9-10` `SUMMARISE`; `src/onboard/summarise.md:1-10`; `src/onboard/session.rs:15-16` `DRAFT`; `src/onboard/draft.md:1-55`

## Module map

The code lives in these files.
Evidence: `src/onboard/mod.rs:1-15`; `src/onboard/llm.rs:1`; `src/onboard/driver.rs:1`; `src/mcp.rs:452-538`

| File | Role |
|---|---|
| `src/onboard/mod.rs` | `Scope` and re-exports |
| `src/onboard/sources.rs` | docs and git sources, and which sources each scope collects |
| `src/onboard/github.rs` | pull requests and issues through `gh` |
| `src/onboard/sessions.rs` | owner messages from Claude Code and Codex logs |
| `src/onboard/redact.rs` | secret-shape redaction |
| `src/onboard/chunk.rs` | chunking and the summary cache |
| `src/onboard/session.rs` | the MCP session, cursor, pages and done reply |
| `src/onboard/llm.rs` | `[llm]` config and the OpenAI-compatible and Anthropic clients |
| `src/onboard/driver.rs` | the built-in driver: consent, map, reduce, interview |
| `src/mcp.rs` | the `onboard`, `onboard_summary` and `onboard_page` tools and the prompts |

<!-- fx-docs verified: 262b71a676f04592659944eeea3a908edb74f1f2 -->
