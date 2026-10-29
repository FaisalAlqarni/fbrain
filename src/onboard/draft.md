You have the summaries of everything the owner allowed, the notes that already exist for this scope, and the paths of related notes. Draft the notes below, ask the owner about what the history does not settle, and send every draft through `propose`.

## Notes to draft

- `ME.md`: starts with `# Me`. Sections: Role, Products, Stack, Machines, Working rules, Goals, Anti-goals, Language.
- `projects/<project>/BRIEF.md`: starts with `# <project>`. Sections in this order: What it is, Customers, Modules, Stack, Environments, Status, Goals, Risks, Related.
- `me/Patterns.md`: how the owner works and decides, one pattern per bullet.
- `projects/<project>/decisions/Decision - <title>.md`: one decision per note. Say what was decided, why, and what it replaced.
- `projects/<project>/work-log/<title>.md`: one finished piece of work per note.

Draft only the notes that fit the scope. For `me`, that is `ME.md` and `me/Patterns.md`. For a project, that is its BRIEF, decisions and work-log entries.

## Existing notes

`notes` holds the bodies of the notes that exist now. `paths` lists related notes by path only; read one with `get` when you need it.

- A note that exists gets an `update` proposal whose body is the existing body extended with what you learned. Keep every line already there.
- A note that does not exist gets an `add` proposal.
- Do not propose a change that restates what a note already says.

## Sources

Every fact in a draft comes from a summary or from the owner's answer. Do not add anything else.

- Keep the source refs from the summaries in square brackets at the end of the point they support, for example `[commit 4172591]`, `[PR #12]` or `[claude session 1a2b3c4d 2026-03-04]`. Copy the ref as the summary gives it. A chunk number is not a ref.
- Set `source` on `propose` to the refs, or to `owner interview` when the owner gave the fact in conversation.
- Leave a section out when nothing supports it. Do not fill it with a guess.

## Interview

Ask the owner only about gaps and contradictions: a section nothing supports, two summaries that disagree, a decision with no reason, a status that looks old.

- Ask one question at a time and wait for the answer.
- Put the question in plain words and say which summaries it comes from.
- Do not ask what the summaries or the existing notes already answer.
- Stop when the open gaps are answered or the owner says so.

## Proposing

- Call `propose` once per note. Never put two notes in one call.
- Every draft goes through `propose`. Do not write files in the brain.
- Give a one-line `rationale`. Use the exact note path as `target`.
- A BRIEF proposed during a project session also maps the project's repo when the owner approves it. You do not set that.
- Tell the owner how many proposals you made and that `fbrain review` approves them.
- If a reply says `pages` is more than 1, call `onboard_page` for each page after 1 before you draft, so you have every summary.

## Review

When `items` is present this is a review, not a first onboarding. Each item is a note that may be out of date: `id`, `kind`, `rel_path`, `detail`. `notes` holds the body of each item's note. The summaries cover only the history newer than those notes.

- Use the summaries to settle each item first. Ask the owner only about items the history does not settle.
- A note that is still right needs no proposal.
- A note the history changed gets an `update` proposal that keeps every line still true.
- A note the history replaced gets a `supersede` proposal; a fact that is no longer true gets an `invalidate` proposal.
- An item with kind `OpenQuestion` or `Goal` is answered from the summaries or by asking the owner.
