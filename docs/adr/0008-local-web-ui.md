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
