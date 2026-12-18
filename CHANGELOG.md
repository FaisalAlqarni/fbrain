# Changelog

## 0.2.1 (2026-12-19)

Settings that save from a browser, updates that cannot drop sections by accident, and briefs agents keep current.

- Fixed: saving on the web page's Settings screen failed from a real browser with "Nothing was written" and `paths: "...\x0d" is not a note path pattern`, so turning on automatic approval (or any other change) never reached `.fbrain.toml`. Browsers send line breaks as CRLF; the page now reads them as LF.
- `fbrain propose --op update` and the MCP `propose` tool refuse an update whose body leaves out a `## ` section the note has, naming the sections. An update replaces the whole note, and an agent that sent only the changed sections would have deleted the rest on approval. `--drop-sections` (MCP: `drop_sections: true`) confirms a removal. The CLI help and the MCP tool description now say that an update replaces the whole note.
- The installed agent rules say to propose a `BRIEF.md` for a project that has none, from what the repo and the session show, before suggesting the onboard prompt for the gaps, and to propose the brief edit in the same batch when a decision, rename, or change of scope, stack or status makes it out of date. Run `fbrain install <harness>` again to pick this up in opencode, which embeds the rules.
- The session brief for a project with no `BRIEF.md` now tells the agent to propose one with `fbrain propose` or the MCP `propose` tool.
- `fbrain lint` has two warnings: L012, a project folder with notes but no `BRIEF.md`, and L013, a `BRIEF.md` whose last commit is older than the project's newest decision or status note (under `decisions/` or `status/`, or named `status` or `<anything> status`) ("brief may be out of date"). Warnings print with ` (warning)`, carry `"warning": true` in `--json`, and do not fail `--strict`; the web page's Health section tags them `warning`. L013 needs git, like L006.

## 0.2.0 (2026-12-17)

The web page, automatic approval, and onboarding from your agent.

- `fbrain ui` is complete: Inbox, review (diff with word-level marks, similar notes beside the proposal, Approve, Edit, Merge into, Reject, Skip, keys `j k a e m r s ?`), Auto-approved (by day, with Undo), Notes (tree, status filter, rendered text, links, history and diffs between versions), Search, Health (with a Fix button that runs `lint --fix`), Stats and Settings (brains, repo maps and `[auto_approve]` as a form with a diff and a confirming step; the `[llm]` key is never shown), in light and dark. There is still no login; it serves `127.0.0.1` only and ignores requests that are not its own. Decisions use the same code as `fbrain review`, `undo` and `lint --fix`. See the README, "Web page", and ADR 0008.
- Automatic approval (`[auto_approve]`, off by default): `fbrain propose` approves a narrow proposal itself when fixed rules pass, `fbrain undo <id>` takes it back within `undo_days`, and `fbrain inbox` and the web page list what was approved. See the README and ADR 0007.
- `fbrain review <id> --reject` now says `rejected <id>` instead of `applied <id>`, and `--json` output has a `decision` field.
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
