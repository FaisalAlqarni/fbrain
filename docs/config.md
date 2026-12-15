# Configuration

This page lists every setting fbrain reads: the brain's `.fbrain.toml`, the `[llm]` table of the user config, the embedding model and the environment variables.

## `.fbrain.toml`

The brain's `.fbrain.toml` holds these keys.
Evidence: `src/brain.rs:14-40` `BrainConfig`; `src/config.rs:47-70` `model_id`; `src/config.rs:247-252` `token_budget`; `src/index/embed.rs:78-83` `spec`

| Key | Default | Meaning |
|---|---|---|
| `name` | folder name | Brain name. |
| `include` | all folders | Folders walked for notes. |
| `model` | `google/embeddinggemma-300m` | Embedding model: `google/embeddinggemma-300m` or `BAAI/bge-m3`. Any other id is an error. |
| `token_budget` | `4000` | Token budget for packing search results. |
| `conflict_threshold` | `0.50` | Cosine similarity above which a proposal counts as a conflict with a note (ADR 0004). |
| `conflict_overlap_min` | `0.6` | Without embeddings: the share of a proposal's distinct terms that a note must contain to count as a conflict. |

### Project mapping

`fbrain brief` maps the working directory to a project:

```toml
[projects.app1]
repos = ["~/code/app1", "~/work/app1-*"]
```

A project matches when the canonicalised working directory starts with one of its `repos` entries as a path prefix. `~` is expanded. A trailing `*` matches any suffix of the entry's last segment. The first project in file order that matches wins. On Windows the comparison ignores case and treats `\` as `/`. With no match, the brief lists the projects instead.
Evidence: `src/config.rs:201-225` `project_for`; `src/config.rs:189-199` `canon`; `src/config.rs:155-165` `norm`

`FBRAIN_MODEL` overrides `model` for one process.
Evidence: `src/config.rs:47-52` `model_id`

### Automatic approval `[auto_approve]`

Off unless the table is present with `enabled = true`. When it is on, `fbrain propose` approves a proposal itself if every rule below passes; anything else stays in the inbox. A bad value (a key that does not exist, an op other than `add` or `update`, a pattern with `..`) is an error when the brain is opened, not a default.
Evidence: `src/config.rs:101-130` `ModelCheck`, `AutoApprove`; `src/config.rs:170-246` `TryFrom<RawAutoApprove>`; `src/config.rs:244-257` `auto_approve`, `undo_days`

```toml
[auto_approve]
enabled = false                  # default off; an absent table is off
ops = ["add", "update"]          # only these two; invalidate and supersede are an error here
paths = ["projects/*/work-log/**", "projects/*/lessons/**"]
max_conflict_score = 0.75        # a similar note above this keeps it for you
max_bytes = 8000                 # body size
undo_days = 7                    # how long `fbrain undo` works
model_check = "off"              # or "if-configured"
allow_remote = false             # a model that is not on this machine needs true
```

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `false` | Turns automatic approval on. |
| `ops` | `["add", "update"]` | Operations that may be approved automatically. |
| `paths` | work-log and lessons of any project | Globs over the target path. `*` matches within one folder or file name, `**` as a whole folder name matches any number of folders. Case matters. |
| `max_conflict_score` | `0.75` | Highest cosine score of a similar note (0 to 1). Equal passes. |
| `max_bytes` | `8000` | Largest proposal body in bytes. |
| `undo_days` | `7` | Days after the approval during which `fbrain undo` works and the change is listed by `fbrain inbox`. Also used when `enabled` is false. |
| `model_check` | `"off"` | `"if-configured"` asks the `[llm]` model when the user config has one; `"off"` never does. |
| `allow_remote` | `false` | With the model check on, an `[llm]` endpoint that is not `localhost`, `127.0.0.1` or `[::1]` is used only when this is `true`. With the model check on and this `false`, a proposal that would need the remote model is kept for review ("the model check is on but the [llm] endpoint is not on this machine; set allow_remote = true to use it"); it is never approved on the rules alone. |

A proposal is approved automatically only when all of these hold, and the commit records the ones that were checked (`fbrain-auto: rules=...`):

1. `enabled`, and the operation is in `ops`.
2. The target matches a glob in `paths`.
3. For `update`: the target is in a `work-log/` folder and the new body keeps every line of the current body unchanged and in order, with more added after it (only a difference in trailing newlines is ignored). The proposal may not carry frontmatter or extra fields, so nothing else in the note changes except the fields fbrain stamps on approval.
4. The body is not empty and is at most `max_bytes`. For an `update` only the appended text counts, so a long work log still takes small additions.
5. The proposal has a `source`.
6. The similar notes were scored by the embedding model (without the model nothing is approved) and the highest score of any other note, whether or not it is high enough to be listed as a conflict, is at most `max_conflict_score`. The answer is the same line for a note over the limit and for a private note that is similar (rule 8), so it does not show whether a private note exists.
7. The body, rationale, source and target match none of the secret and personal-data patterns of `src/onboard/redact.rs` (the ones onboarding redacts): key prefixes, names that contain `secret`, `password`, `passwd`, `api_key`, `private_key` or `access_key` followed by `=` or `:` (a name that only contains `token` needs a value that looks like a credential: 8 or more characters with letters and digits, or a quoted string, so `max_tokens: 4096` passes), `password is ...`, `Bearer ...`, JWTs, passwords in URLs, private key blocks, email addresses (not `git@host:path` or `name@2026-12.md`) and phone numbers (`+` or `00` and 9 to 15 digits, or the local layouts `(555) 123-4567`, `555-123-4567`, `055 123 4567`; other runs of numbers pass). For an update only the appended text is scanned. It is a pattern list and catches what it knows.
8. Always manual, whatever the config says: `ME.md` and anything under `me/`; anything under a `decisions/` folder; `invalidate` and `supersede`; a proposal that sets or changes `private`, or whose target is private; a protected target, superseded note or similar note (the notes `review` asks `--force` for); any private note that is similar to the proposal (checked last, so that no other answer depends on it). A target, or a folder above it, that is a symlink is never approved, and the paths above are checked on the real path too.

An approval happens under a lock, one at a time per brain; a propose that cannot get it within 10 seconds keeps its proposal for review ("another approval is running"). The commit is accepted as an automatic approval (for the list, `undo` and the digest) only when its parent is the commit `fbrain: propose <id>`, it deletes `inbox/<id>.md` and changes the one note that proposal names, and that note is one automatic approval may touch; a trailer alone, which anyone who can commit can write, does not count. An undo counts only when its subject is `undo <id>` and it is the exact inverse of the approval.

The brain must be a git repository, because the change is committed and has to be undoable; the proposal file is committed first (`inbox/` must not be ignored by git), so that `fbrain undo` can put it back. The proposal that was checked is the one applied: if the file in `inbox/` is not exactly what `propose` wrote (an agent edited it meanwhile), or the target note changed or has uncommitted changes, nothing is approved. If anything fails while approving (a git error, a hook, a file that cannot be written), every file is put back as it was, nothing stays staged, the proposal stays in the inbox and `propose` says why (`kept for review: ...`). MCP `propose` never approves automatically; only the CLI `fbrain propose` does.
Evidence: `src/auto.rs:138-252` `check`; `src/auto.rs:57-80` `glob_match`; `src/auto.rs:124-136` `appended`; `src/auto.rs:329-545` `unsafe_path`, `decide`, `rollback`, `lock`; `src/auto.rs:870-936` `is_genuine`; `src/proposals.rs:324-380` `Scan`, `conflicts`

The approval is the same code as `fbrain review --approve` (`review::apply_with`) with two trailers on the commit: `fbrain-auto: rules=<names>; model=<approve|none>` and `fbrain-proposer: <who proposed it>`.
Evidence: `src/review.rs:843-885` `apply_with`, `apply_loaded`; `src/brain.rs:208-224` `git_commit_trailers`

`fbrain undo <id>` (owner only, like `review`) reverts that commit with a commit `undo <id>`, which also puts the proposal file back in the inbox. It refuses, and changes nothing, when the change is older than `undo_days`, is not an automatic approval, was already undone, a file it touched has uncommitted changes, or a later edit of the same notes means the revert does not apply cleanly.
`fbrain inbox` lists the automatic approvals still inside the window, from the git log: id, path, rules, model verdict, commit, days left, and `new` for those made after your last `fbrain inbox` at a terminal. That time is kept in `<cache dir>/inbox-seen/`, not in the brain. `fbrain inbox --auto` prints only that list, and with `--json` it is a JSON array of entries; `fbrain inbox --json` is always the plain list of pending proposals.
Evidence: `src/auto.rs:1001-1081` `undo`; `src/auto.rs:938-964` `digest`; `src/auto.rs:966-1000` `seen_file`, `mark_seen`; `src/auto.rs:839-868` `is_inverse`; `src/cli.rs:1017-1100` `Inbox`, `Undo`

The model check is off by default. It runs only after every rule above passed, and only with `model_check = "if-configured"` and an `[llm]` table in the user config (a remote endpoint also needs `allow_remote = true`). If the model check is on and the model cannot be used because the endpoint is remote and not allowed, the `[llm]` table does not load, the call fails or it takes more than 30 seconds, the proposal is kept for review; the rules alone never approve when you asked for a model check. With no `[llm]` table at all, nothing is configured and `model=none` is recorded. The model gets the proposal, the current note and the similar notes, never `ME.md` or anything under `me/` and never a private note (cut to 12,000, 8,000 and 2,000 characters, passed through the onboarding redaction) and must answer exactly `{"verdict":"approve"|"review","reason":"..."}`. Anything else keeps the proposal in the inbox: `review`, text around the JSON, a code fence, an error, no answer within 30 seconds, an `[llm]` table that does not load (http to a remote host, a missing key). `model=approve` is then in the commit. The provider client, key handling and http rule are those of onboarding (see below). With `allow_remote = true`, these note texts are sent to the remote endpoint without a prompt: setting both is the consent.
Evidence: `src/auto.rs:546-654` `MODEL_SYSTEM`, `parse_answer`, `model_check`; `src/onboard/llm.rs:213-232` `complete_within`

## User config `[llm]`

`fbrain onboard` and `fbrain interview` use a model through the `[llm]` table of the user config file. It does not go in `.fbrain.toml`, which is committed: both commands refuse to run when that file has an `[llm]` table.
Evidence: `src/cli.rs:474-492` `refuse_llm_in_brain`; `src/brain.rs:37-39` `BrainConfig::llm`; `src/config.rs:428-444` `llm_table`; `src/onboard/llm.rs:10-18` `LlmConfig`; `src/onboard/llm.rs:129-134` `default_url`; `src/onboard/llm.rs:150-203` `Llm::from_config`

```toml
[llm]
provider = "openai"            # or "anthropic"
base_url = "http://localhost:11434/v1"   # default: the provider's public API
model = "llama3.1"
api_key_env = "OPENAI_API_KEY" # or api_key = "..."
chunk_tokens = 3000            # optional
```

A local endpoint (`localhost`, `127.0.0.1`, `[::1]`) needs no key and gets every source without a prompt, with chunks of 3000 tokens unless `chunk_tokens` is set. `chunk_tokens` and the 3000 default apply to the built-in driver only; an agent over MCP always gets chunks of 8000 tokens. Any other endpoint needs a key and `https`, shows the source list with sizes first, starts with session logs unticked and sends nothing until Enter. If `api_key` is in the file and other users can read it (Unix only; Windows has no such check), fbrain warns on stderr, also when `api_key_env` is set too; run `chmod 600` on it. `fbrain init` and `doctor --fix` keep this table, comments and the file mode.
Evidence: `src/onboard/llm.rs:113-147` `is_loopback`; `src/onboard/llm.rs:150-203` `Llm::from_config`; `src/onboard/llm.rs:402-416` `warn_if_readable`; `src/onboard/session.rs:31-43` `chunk_tokens`; `src/onboard/driver.rs:75-121` `consent`; `src/config.rs:299-327` `UserConfig::save`; `src/config.rs:373-392` `write_like`

Onboarding caches chunk summaries in `<cache dir>/onboard`, one file per chunk, outside the brain. The built-in driver stops after 10 tool-only turns (it asks you; Enter continues, `/next` moves to the next scope, `/done` ends the run), 20 calls in one reply, 300 calls in one scope and 50 proposals in one run. Type `/next` at any question to end the current scope, or `/done` to end the run. When the chunk summaries total more than 24,000 characters (local) or 160,000 (remote), the driver summarises them again in groups until they fit before it drafts. On Unix the cache folder is created with mode 0700. A run against a remote endpoint that includes `brain:notes` sends your non-private notes through `search` and `get`; a remote review needs it.
Evidence: `src/onboard/chunk.rs:104-159` `Cache`; `src/onboard/driver.rs:231-240` `MAX_REPLY_CALLS`; `src/onboard/driver.rs:248-357` `interview`; `src/onboard/driver.rs:177-229` `reduce`; `src/onboard/driver.rs:400-417` `run_scope`

## Model

`fbrain init` (unless `--no-model` is passed) and `fbrain doctor --fix` download the model once into
`<cache dir>/models/<owner>--<name>`. The default is the q4 ONNX export of EmbeddingGemma-300M from
`onnx-community/embeddinggemma-300m-ONNX` (about 190 MB); `BAAI/bge-m3` is the int8 ONNX export from
`Xenova/bge-m3`. Each is fetched at one pinned revision, and every file must match its
SHA-256 sum in the source before the temp folder is renamed into place. `fbrain doctor` re-checks the sums
and prints `fail: model: checksum mismatch: <file>` for a changed file; `fbrain doctor --fix` fetches it again.
After the download fbrain never uses the network.
Evidence: `src/index/embed.rs:34-88` `GEMMA`; `src/index/embed.rs:92-104` `ModelError`; `src/index/embed.rs:200-242` `ensure_model`; `src/doctor.rs:33-41` `Check::line`; `src/doctor.rs:63-83` `run`

> [!NOTE]
> Open question: the earlier text gave the `BAAI/bge-m3` download as about 570 MB. The code does not record a size, so this page no longer states one.

EmbeddingGemma is published under Google's Gemma terms. fbrain does not bundle it; your machine downloads it.
Evidence: `src/index/embed.rs:200-242` `ensure_model`

Vectors are truncated to 256 dimensions and re-normalised for EmbeddingGemma (it is trained for this),
and kept at 1024 for bge-m3. Queries and documents get the model card's task prefixes.
Evidence: `src/index/embed.rs:34-76` `GEMMA`; `src/index/embed.rs:400-408` `Embedder::embed_queries`; `src/index/embed.rs:469-479`

Without the model, `fbrain search` still works on keywords and prints
`semantic search off: model not downloaded, run fbrain doctor --fix` on stderr.
Evidence: `src/cli.rs:352`

Changing the model id, its revision, its prompt prefixes or its dimension rebuilds the whole index and
re-embeds every chunk on the next command.
Evidence: `src/index/mod.rs:49-56` `Cached`

## Environment

fbrain reads these environment variables.
Evidence: `src/index/embed.rs:217-218`; `src/index/embed.rs:257-266`; `src/config.rs:258-265` `cache_dir`; `src/harness/claude_code.rs:7-12`; `src/harness/codex.rs:19-24`; `src/onboard/sessions.rs:254-262` `source`; `src/onboard/session.rs:24-43` `test_chunk_tokens`; `src/onboard/llm.rs:123-127` `is_local`; `src/onboard/driver.rs:177-185` `summary_budget`; `src/serve.rs:25-31` `start_wait`

| Variable | Effect |
|---|---|
| `FBRAIN_OFFLINE=1` | Every download attempt fails with `offline: network disabled (FBRAIN_OFFLINE=1)`. Tests and CI use it to prove no network use. |
| `FBRAIN_MODEL` | Model id, above `.fbrain.toml`. |
| `FBRAIN_CACHE_DIR` | The cache folder (default: the OS cache dir plus `fbrain`). Holds the index, the model and `onboard/`. |
| `CLAUDE_CONFIG_DIR` | Where onboarding looks for Claude Code session logs: `$CLAUDE_CONFIG_DIR/projects`. Default `~/.claude/projects`. |
| `CODEX_HOME` | Where onboarding looks for Codex session logs: `$CODEX_HOME/sessions`. Default `~/.codex/sessions`. |
| `FBRAIN_TEST_MODEL_DIR` | A folder holding the default model's files (`tokenizer.json`, `onnx/model_q4.onnx`, `onnx/model_q4.onnx_data`). Replaces Hugging Face as the download source. Tests that need a model read it and fail when it is unset. |
| `FBRAIN_TEST_CHUNK_TOKENS` | Size of an onboarding chunk in tokens (four characters each), above `[llm]` and the built-in 8000. Tests use small values to get several chunks from a small repo. |
| `FBRAIN_TEST_TREAT_AS_REMOTE=1` | An `[llm]` endpoint on `localhost` counts as remote, so the consent prompt and the key check apply. Tests use it with the local stub provider. |
| `FBRAIN_TEST_REDUCE_CHARS` | The character budget for summaries in the built-in driver, above the built-in 24,000 (local) and 160,000 (remote). Tests use a small value to trigger the reduce step. |
| `FBRAIN_TEST_AUTO_MODEL_TIMEOUT_MS` | How long the model check of automatic approval waits for an answer, instead of 30 seconds. Tests use a small value with a server that never answers. |
| `FBRAIN_TEST_START_WAIT_MS` | How long a client waits for a resident process it started to become ready (default 3000). CI raises it because many tests load the model at once. |

## Test model

Tests use `onnx-community/embeddinggemma-300m-ONNX` at revision `5090578d9565bb06545b4552f76e6bc2c93e4a66`.
CI downloads it, checks the sums and caches it under that revision, then exports `FBRAIN_TEST_MODEL_DIR`.
Evidence: `src/index/embed.rs:34-38` `GEMMA`; `.github/workflows/ci.yml:26-32`

## Build notes

`ort` is pinned to `=2.0.0-rc.15` and downloads a prebuilt ONNX Runtime at build time. Tokenisation uses
`tokenizers` with the `fancy-regex` backend. HTTPS uses `ureq` with rustls.
Evidence: `Cargo.toml:24` `ort`; `Cargo.toml:32` `tokenizers`; `Cargo.toml:37` `ureq`

<!-- fx-docs verified: 262b71a676f04592659944eeea3a908edb74f1f2 -->
