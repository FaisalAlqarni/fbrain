# 0007: Rules may approve narrow proposals; a model is optional; the owner can undo

Status: accepted. Amends the rule that agents propose and only the owner approves
(README "Review proposals"; `review` is owner-only through `owner()`).

## Context

Most proposals an agent makes are work-log lines and lessons that the owner approves without a second
look. Reviewing them one by one is the cost that makes the inbox pile up. The rule "agents propose, only
the owner approves" protects the notes that matter (who the owner is, decisions, anything private); it
does not need to protect an appended line in a work log if the owner can see it and take it back.

## Decision

1. The owner may opt in, per brain, with `[auto_approve]` in `.fbrain.toml`. Without the table, or with
   `enabled = false`, nothing changes: every proposal waits for the owner.
2. When it is on, `fbrain propose` approves a proposal after writing it, through the same code as
   `fbrain review --approve`, only when fixed rules all pass (`src/auto.rs` `check`; list in
   `docs/config.md`): an `add`, or an `update` that only appends to a work log; a path in `paths`; a
   small body (for an update, a small addition); a source; every other note scored by the embedding model and
   none over `max_conflict_score`; no secret or personal-data pattern from onboarding's redaction. The rules are code, not a model's judgement.
3. Some proposals are never approved this way, whatever the config says: `ME.md` and `me/`, `decisions/`,
   invalidate and supersede, anything that sets or touches `private`, protected notes, and any case where
   a private note is similar to the proposal.
4. Every doubt fails toward the inbox: no embedding model, a git or write error, an unreadable note, a
   hook that fails, a model that does not answer cleanly. The proposal then stays as it was and `propose`
   says why.
5. A model is an extra gate and never the reason to approve. It is off by default. When
   `model_check = "if-configured"` and the user config has `[llm]`, it is asked after the rules pass and must
   answer exactly `{"verdict":"approve",...}`; a model that is not on this machine is used only with
   `allow_remote = true`. If it is asked for and cannot run (remote and not allowed, an error, a
   timeout), the proposal stays in the inbox; the rules alone never approve then. Without `[llm]` fbrain
   stays model-free.
6. What is approved is what was checked: the exact proposal is applied, not its file read again, and a file
   that differs from what `propose` wrote, a failed approval (everything is put back) or a symlink on the
   target path keeps the proposal in the inbox. Only a commit whose parent is that proposal's commit, that
   changes just the proposal's target, counts as an automatic approval; a forged trailer does not.
7. The owner can take it back. The approval is a normal commit with trailers
   `fbrain-auto: rules=...; model=...` and `fbrain-proposer: ...`; the proposal file is committed just
   before it. `fbrain undo <id>` (owner-only) reverts the commit within `undo_days` and the proposal is
   in the inbox again. `fbrain inbox` lists the approvals still inside the window, so nothing happens
   out of sight.

## Consequences

- The brain must be a git repository for automatic approval, and `inbox/` must not be ignored by git;
  otherwise proposals stay in the inbox.
- History holds two commits per automatic approval (the proposal, then the approval). Undo is a
  plain `git revert` and works with ordinary git tools too.
- Whoever can run `fbrain propose` can cause an approval inside the allowed paths. This is the point of
  the feature and its limit: the allowed paths are the part of the brain the owner accepts that exposure
  for, and the owner's own `review` guard (terminal and no agent marker) is unchanged.
- A remote `[llm]` receives the proposal, the current note and similar notes (never private ones or `me/`,
  scrubbed by the onboarding redaction) only with `model_check = "if-configured"` and `allow_remote = true`.
- `fbrain inbox --json` is unchanged, a list of pending proposals; `fbrain inbox --auto` prints only the
  automatic approvals (with `--json`, an array).

## Not done

- A change to a note the owner edited recently is not held back (the plan listed it); the append-only
  rule and the undo window cover updates.
- MCP `propose` does not approve automatically; only the CLI `fbrain propose` does.

## Seen in the web page

`fbrain ui` shows the same list as `fbrain inbox --auto` on its Auto-approved screen, grouped by day with
the rules that passed, the model verdict, the proposer and the commit, and its Undo button calls the same
`auto::undo`; a refusal is shown as the message the CLI would print. Opening that screen counts as a look,
as `fbrain inbox` does. The auto-approval settings can be edited there too (Settings, with a diff and a
confirming step), and are checked by the same parsing that rejects a bad `[auto_approve]` at start-up.
