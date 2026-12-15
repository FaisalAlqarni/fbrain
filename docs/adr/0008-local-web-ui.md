# 0008: The web page is local, one-time-link, read-only unless the owner started it

Status: accepted. Adds a surface to "agents propose, only the owner approves"; the owner check is
the same one `review` uses.

## Context

Reviewing proposals needs diffs and conflicts side by side, which a terminal does badly. A page on
localhost is the smallest thing that does. A local web server is also reachable by every program
and every web page on the machine, so it must not be a way around the owner check.

## Decision

1. `fbrain ui` binds `127.0.0.1` only, with one small synchronous server crate (`tiny_http`), pages
   rendered in Rust, assets compiled in, no framework, no build step, nothing loaded from a network.
2. Owner check at start, as for `review` (`cli::owner()`, or the hidden `--yes-i-am-faisal`). If it fails
   the server is read-only: it has no write route, and it never shows a private note.
3. Access is a one-time token printed in the terminal, kept in memory, traded for an HttpOnly,
   SameSite=Strict session cookie; everything but `/login` and the fixed asset list needs the cookie.
4. Every request must carry `Host` equal to the server's own `127.0.0.1:<port>` or `localhost:<port>`
   (DNS rebinding). Writes are POST only, with the cookie, a per-session token in the form, and an
   `Origin` equal to the server's own; no CORS headers are ever sent.
5. Every response carries a CSP that allows only this server's files (no inline script or style),
   `nosniff`, `no-referrer` and `no-store`.

## Consequences

A program running as the owner on the same machine can still read the terminal or drive the browser;
this is the strength of the terminal check, not more. The login link is single use, so a restart is
needed for a second browser. The tests in `tests/ui_security.rs` spawn the binary and check each rule.
