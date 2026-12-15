# 0008: The web page is local and has no login; agents approve only on the owner's word

Status: accepted. Amends "agents propose, only the owner approves" (README "Review proposals").

## Context

Reviewing proposals needs diffs and conflicts side by side, which a terminal does badly. A page on
localhost is the smallest thing that does. The owner works alone on his own machine and wants it to
work without friction: no login, no tokens. An earlier draft had a one-time login link, a session
cookie and a read-only mode; the owner decided against it ("I just want it to work").

## Decision

1. `fbrain ui` binds `127.0.0.1` only, with one small synchronous server crate (`tiny_http`), pages
   rendered in Rust, assets compiled in, no framework, no build step, nothing loaded from a network.
2. No login, no session, no read-only mode, no owner check in the page. Everything works for whoever
   opens `http://127.0.0.1:<port>/`. Private notes are shown, marked private.
3. Two invisible checks stay, because a random website in the owner's browser can otherwise reach
   `127.0.0.1`: `Host` must be the server's own `127.0.0.1:<port>` or `localhost:<port>` (DNS
   rebinding), and a write (POST) must carry an `Origin` equal to that. No CORS headers are sent.
4. Every response carries a CSP that allows only this server's files (no inline script or style),
   `nosniff`, `Referrer-Policy: same-origin` (with `no-referrer` Chrome sends `Origin: null` and the
   form is refused) and `no-store`.
5. Agents do not drive the page. For the CLI, `--yes-i-am-faisal` is now documented in `--help`
   ("the owner told you to do this"), and the agent rules say: read and check any time; approve,
   reject, merge or undo only when the owner tells you to in the session.

## Consequences

Any program on the machine can use the page, as it could run `fbrain review --yes-i-am-faisal`
already: the terminal check was always a convention, not a boundary. `tiny_http` 0.12 allocates the
declared `Content-Length` when it drops a request whose body was not read, so a request with an absurd
length can abort the process; it cannot be refused earlier with this crate. `tests/ui_security.rs`
spawns the binary and checks each remaining rule.

## The screens (added when they were built)

Inbox, review, Auto-approved, Notes, Search, Health, Stats and Settings. Each page is read through the same
library code as the CLI; the writes are the same code too (`review::apply`, `auto::undo`, `lint::run` with
fixes). Nothing is a second implementation of a rule.

- A decision on a protected note needs the note's path typed; a refusal or failure is shown and changes
  nothing.
- Notes render markdown with a small renderer of our own: every character is escaped, raw HTML is shown as
  text, and a link is made only for `http(s)` and for notes of the brain.
- Settings never writes on the first post. A preview builds the new text with `toml_edit` (comments and keys
  fbrain does not own stay), checks it with the parsing the rest of fbrain uses and shows the diff; the
  second, confirming post builds it again and refuses if the file changed in between. An API key is never
  sent to the browser, not even inside a diff. The brain's `.fbrain.toml` is written, not committed.
- The signature on the decision bar is set in Homemade Apple (Apache-2.0, Font Diner), the Latin subset,
  compiled into the binary like the other assets; its licence is in `src/ui/assets/fonts/`.
