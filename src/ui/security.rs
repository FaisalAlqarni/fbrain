//! The invisible checks every request passes: it must be addressed to this server by its own
//! name (not a rebinding site), and a write must come from this server's own pages. There is no
//! login. Pure functions, so each rule has a unit test.

use super::Reply;

/// The largest request body read: the forms here are a few bytes.
pub const MAX_BODY: usize = 1 << 20;

/// Nothing is loaded from anywhere but this server; no inline script or style, no frames, no
/// forms posting elsewhere.
pub const CSP: &str = "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' data:; font-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

/// `Host` must be present once and be exactly this server's own name and port: anything else is a
/// DNS rebinding attempt or a client that is not a browser on this machine.
pub fn host_ok(hosts: &[String], port: u16) -> bool {
    match hosts {
        [h] => {
            let h = h.to_ascii_lowercase();
            h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}")
        }
        _ => false,
    }
}

/// `Origin` of a write must be present once and be this server's own origin. (The pages send
/// `Referrer-Policy: same-origin`, so a browser posting from them sends exactly this.)
pub fn origin_ok(origins: &[String], port: u16) -> bool {
    match origins {
        [o] => {
            let o = o.to_ascii_lowercase();
            o == format!("http://127.0.0.1:{port}") || o == format!("http://localhost:{port}")
        }
        _ => false,
    }
}

/// The headers every response carries, whatever it is: pages, assets, redirects and errors.
pub fn harden(reply: &mut Reply) {
    reply.headers.retain(|(k, _)| {
        ![
            "Content-Security-Policy",
            "X-Content-Type-Options",
            "Referrer-Policy",
            "Cache-Control",
        ]
        .iter()
        .any(|h| h.eq_ignore_ascii_case(k))
    });
    reply.headers.push(("Content-Security-Policy", CSP.into()));
    reply
        .headers
        .push(("X-Content-Type-Options", "nosniff".into()));
    // Same-origin, not none: with `no-referrer` Chrome sends `Origin: null` on a form post.
    reply
        .headers
        .push(("Referrer-Policy", "same-origin".into()));
    reply.headers.push(("Cache-Control", "no-store".into()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn host_must_be_ours_exactly() {
        assert!(host_ok(&s(&["127.0.0.1:4000"]), 4000));
        assert!(host_ok(&s(&["localhost:4000"]), 4000));
        assert!(host_ok(&s(&["LOCALHOST:4000"]), 4000));
        for bad in [
            "127.0.0.1",
            "127.0.0.1:4001",
            "evil.example:4000",
            "127.0.0.1:4000.evil.example",
            "localhost.evil.example:4000",
            "0.0.0.0:4000",
            "[::1]:4000",
            "",
        ] {
            assert!(!host_ok(&s(&[bad]), 4000), "{bad}");
        }
        assert!(!host_ok(&[], 4000));
        assert!(!host_ok(&s(&["127.0.0.1:4000", "evil.example"]), 4000));
    }

    #[test]
    fn origin_must_be_ours_exactly() {
        assert!(origin_ok(&s(&["http://127.0.0.1:4000"]), 4000));
        assert!(origin_ok(&s(&["http://localhost:4000"]), 4000));
        for bad in [
            "null",
            "https://127.0.0.1:4000",
            "http://127.0.0.1:4001",
            "http://127.0.0.1:4000.evil.example",
            "http://evil.example",
            "http://127.0.0.1:4000/",
        ] {
            assert!(!origin_ok(&s(&[bad]), 4000), "{bad}");
        }
        assert!(!origin_ok(&[], 4000));
    }

    #[test]
    fn harden_replaces_earlier_values() {
        let mut r = Reply::new(200, "text/plain", "x");
        r.headers.push(("Cache-Control", "max-age=99".into()));
        harden(&mut r);
        let all: Vec<_> = r
            .headers
            .iter()
            .filter(|(k, _)| *k == "Cache-Control")
            .collect();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].1, "no-store");
        let rp = r.headers.iter().find(|(k, _)| *k == "Referrer-Policy");
        assert_eq!(rp.unwrap().1, "same-origin");
    }
}
