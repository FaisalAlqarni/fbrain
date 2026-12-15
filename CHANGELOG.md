# Changelog

## Unreleased

- New `fbrain ui`: a local web page on 127.0.0.1 with no login (it ignores requests not addressed to its own name and takes changes only from its own pages). This release has the frame, the rail with live counts and the theme setting; the screens follow.
- `--yes-i-am-faisal` now shows in the help of `review`, `undo`, `inbox`, `lint --fix` and `fm-set` ("the owner told you to do this"), and the installed agent rules let an agent approve, reject, merge or undo only when you tell it to in the session.
- Onboarding and review run from your agent: the MCP tools `onboard`, `onboard_summary` and `onboard_page`, and the prompts `/mcp__fbrain__onboard` and `/mcp__fbrain__review` in Claude Code. Sources are repo docs, git history, GitHub pull requests and issues (through `gh`), and your typed Claude Code and Codex session messages, redacted for known key formats and listed before use.
- New `[llm]` table in the user config (`provider` `openai` or `anthropic`, `base_url`, `model`, `api_key_env` or `api_key`, `chunk_tokens`). With it, `fbrain onboard` and `fbrain interview` run the same flow in the terminal. A remote endpoint shows a consent list first.
- The interactive question form is gone. Without `[llm]` and without `--answers`, `fbrain onboard` and `fbrain interview` say how to start and exit 1. `--answers` and `--print-questions` work as before, except the README is no longer used to prefill "What it is".
- Run `fbrain install <harness>` again so the installed rules stop suggesting `fbrain interview <project>`. opencode embeds the rules when it installs.

## 0.1.1 (2026-10-24)

Fixes for macOS and Windows.

- macOS: the resident process now starts. It failed with "cannot listen: unsupported" because a socket's file mode cannot be set there, so search stayed keyword-only. The socket's 0700 folder and the token keep other users out.
- Windows: a server started by `fbrain search` no longer inherits the search's stdout and stderr. A program reading that output (an agent's shell tool, for example) waited until the server's idle exit, up to 30 minutes.
- Windows: Claude Code and opencode config is found under `USERPROFILE`, where those tools look.
- Windows: brain paths are stored and shown as `C:\...`, without the `\\?\` prefix.
- macOS: a refused permission change reported as `ENOTSUP` is skipped like other unsupported ones, instead of failing a review.
- Release builds: Windows links the dynamic MSVC runtime (install the Visual C++ Redistributable), macOS targets 13.4 and links clang's runtime.

## 0.1.0 (2026-10-24)

First release.

- Brains: `init` (new or `--adopt` an existing folder), `brains`, `get`, `lint`, `reindex`.
- Search: BM25 plus EmbeddingGemma-300M embeddings (CPU, local), validity windows, one-hop link expansion, token-budget packing, explanations. `BAAI/bge-m3` is selectable.
- Resident process (`fbrain serve`, hidden): one per user, starts on demand, exits when idle. Search falls back to keywords with a notice when it is unavailable.
- Writes: `propose` writes to `inbox/` with conflict candidates; `inbox` and `review` apply, edit, merge, supersede or reject, one git commit per proposal.
- Interviews: `onboard` and `interview` produce proposals.
- Agents: `install` and `uninstall` for Claude Code, Codex and opencode; `brief` session payload; `mcp` stdio server; `doctor`.
- Releases: cargo-dist archives with shell and PowerShell installers for Linux x64 and arm64, macOS arm64 and Windows x64 and arm64. No Intel macOS build.
