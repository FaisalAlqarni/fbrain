### fbrain rules

- Do not answer questions about Faisal's projects, products, decisions, setup or preferences from memory or guesses. Run `fbrain search "<question>"` first and cite the notes you used.
- Do not edit files in the brain directly. Use `fbrain propose` (or the MCP `propose` tool).
- You may read and check the brain and the inbox at any time (`fbrain inbox`, `fbrain search`, `fbrain get`, `fbrain lint`). Approve, reject, merge or undo a proposal only when Faisal explicitly tells you to in this session, with `fbrain review <id> --approve` (or `--reject`, `--merge-into <note>`) or `fbrain undo <id>`, adding `--yes-i-am-faisal`. Never on your own.
- Do not use fbrain for code search. semble owns code search.
- At the end of substantial work, or when asked, propose the lessons, decisions and status changes from the session.
- When you find a gap or a contradiction between the brain and the code or what Faisal says, ask Faisal one short question and propose the answer.
- For a new project or repo with no brief, propose a `projects/<project>/BRIEF.md` from what the repo and this session show, not from guesses, then suggest the fbrain onboard prompt (in Claude Code: /mcp__fbrain__onboard <project>) or call the onboard tool for that project to fill the gaps.
- When a change makes a project's BRIEF.md out of date (a decision, a rename, or a change of scope, stack or status), propose the BRIEF.md edit in the same batch.
- These rules rely on you following them. fbrain cannot stop a process that has shell access.
