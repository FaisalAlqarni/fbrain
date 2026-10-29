# Configuration

## `.fbrain.toml`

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

`FBRAIN_MODEL` overrides `model` for one process.

## User config `[llm]`

`fbrain onboard` and `fbrain interview` use a model through the `[llm]` table of the user config file (not `.fbrain.toml`, which is committed; an `[llm]` there is an error).

```toml
[llm]
provider = "openai"            # or "anthropic"
base_url = "http://localhost:11434/v1"   # default: the provider's public API
model = "llama3.1"
api_key_env = "OPENAI_API_KEY" # or api_key = "..."
chunk_tokens = 3000            # optional
```

A local endpoint (`localhost`, `127.0.0.1`, `[::1]`) needs no key and gets every source without a prompt, with chunks of 3000 tokens unless `chunk_tokens` is set. `chunk_tokens` and the 3000 default apply to the built-in driver only; an agent over MCP always gets chunks of 8000 tokens. Any other endpoint needs a key, shows the source list with sizes first, starts with session logs unticked and sends nothing until Enter. If `api_key` is in the file and other users can read it (Unix only; Windows has no such check), fbrain warns on stderr, also when `api_key_env` is set too; run `chmod 600` on it. `fbrain init` and `doctor --fix` keep this table, comments and the file mode.

Onboarding caches chunk summaries in `<cache dir>/onboard`, one file per chunk, outside the brain. The built-in driver stops after 10 tool-only turns (it asks you; Enter continues, `/next` moves to the next scope, `/done` ends the run), 20 calls in one reply, 300 calls in one scope and 50 proposals in one run. Type `/next` at any question to end the current scope, or `/done` to end the run. When the chunk summaries total more than 24,000 characters (local) or 160,000 (remote), the driver summarises them again in groups until they fit before it drafts. On Unix the cache folder is created with mode 0700. A run against a remote endpoint that includes `brain:notes` sends your non-private notes through `search` and `get`; a remote review needs it.

## Model

`fbrain init` (unless `--no-model` is passed) and `fbrain doctor --fix` download the model once into
`<cache dir>/models/<owner>--<name>`. The default is the q4 ONNX export of EmbeddingGemma-300M from
`onnx-community/embeddinggemma-300m-ONNX` (about 190 MB); `BAAI/bge-m3` is the int8 ONNX export from
`Xenova/bge-m3` (about 570 MB). Each is fetched at one pinned revision, and every file must match its
SHA-256 sum in the source before the temp folder is renamed into place. `fbrain doctor` re-checks the sums
and prints `fail: model: checksum mismatch: <file>` for a changed file; `fbrain doctor --fix` fetches it again.
After the download fbrain never uses the network.

EmbeddingGemma is published under Google's Gemma terms. fbrain does not bundle it; your machine downloads it.

Vectors are truncated to 256 dimensions and re-normalised for EmbeddingGemma (it is trained for this),
and kept at 1024 for bge-m3. Queries and documents get the model card's task prefixes.

Without the model, `fbrain search` still works on keywords and prints
`semantic search off: model not downloaded, run fbrain doctor --fix` on stderr.

Changing the model id, its revision, its prompt prefixes or its dimension rebuilds the whole index and
re-embeds every chunk on the next command.

## Environment

| Variable | Effect |
|---|---|
| `FBRAIN_OFFLINE=1` | Every download attempt fails with `offline: network disabled (FBRAIN_OFFLINE=1)`. Tests and CI use it to prove no network use. |
| `FBRAIN_MODEL` | Model id, above `.fbrain.toml`. |
| `FBRAIN_CACHE_DIR` | The cache folder (default: the OS cache dir plus `fbrain`). Holds the index, the model and `onboard/`. |
| `CLAUDE_CONFIG_DIR` | Where onboarding looks for Claude Code session logs: `$CLAUDE_CONFIG_DIR/projects`. Default `~/.claude/projects`. |
| `CODEX_HOME` | Where onboarding looks for Codex session logs: `$CODEX_HOME/sessions`. Default `~/.codex/sessions`. |
| `FBRAIN_TEST_MODEL_DIR` | A folder holding the default model's files (`tokenizer.json`, `onnx/model_q4.onnx`, `onnx/model_q4.onnx_data`). Replaces Hugging Face as the download source. Tests that need a model read it and fail when it is unset. |
| `FBRAIN_TEST_CHUNK_TOKENS` | Size of an onboarding chunk in tokens (four characters each), above the built-in 8000. Tests use small values to get several chunks from a small repo. |
| `FBRAIN_TEST_TREAT_AS_REMOTE=1` | An `[llm]` endpoint on `localhost` counts as remote, so the consent prompt and the key check apply. Tests use it with the local stub provider. |
| `FBRAIN_TEST_REDUCE_CHARS` | The character budget for summaries in the built-in driver, above the built-in 24,000 (local) and 160,000 (remote). Tests use a small value to trigger the reduce step. |
| `FBRAIN_TEST_START_WAIT_MS` | How long a client waits for a resident process it started to become ready (default 3000). CI raises it because many tests load the model at once. |

## Test model

Tests use `onnx-community/embeddinggemma-300m-ONNX` at revision `5090578d9565bb06545b4552f76e6bc2c93e4a66`.
CI downloads it, checks the sums and caches it under that revision, then exports `FBRAIN_TEST_MODEL_DIR`.

## Build notes

`ort` is pinned to `=2.0.0-rc.15` and downloads a prebuilt ONNX Runtime at build time. Tokenisation uses
`tokenizers` with the `onig` regex backend. HTTPS uses `ureq` with rustls.
