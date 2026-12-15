//! The checks every request passes before a page is built. Pure functions and one small piece of
//! state (`Auth`), so each rule has a unit test. Nothing here writes to disk or logs.

use super::Reply;
use anyhow::{anyhow, Result};
use std::sync::Mutex;

/// The session cookie's name.
pub const COOKIE: &str = "fbrain_session";

/// The largest request body read: the forms here are a few bytes.
pub const MAX_BODY: usize = 1 << 20;

/// Nothing is loaded from anywhere but this server; no inline script or style, no frames, no
/// forms posting elsewhere.
pub const CSP: &str = "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' data:; font-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

/// `n` random bytes from the operating system, as lowercase hex.
pub fn random_hex(n: usize) -> Result<String> {
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("cannot get random bytes: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Equality that takes the same time wherever the strings differ. The length is not secret:
/// every token and id here has a fixed length.
pub fn ct_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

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

/// `Origin` of a write must be present once and be this server's own origin.
pub fn origin_ok(origins: &[String], port: u16) -> bool {
    match origins {
        [o] => {
            let o = o.to_ascii_lowercase();
            o == format!("http://127.0.0.1:{port}") || o == format!("http://localhost:{port}")
        }
        _ => false,
    }
}

/// The value of cookie `name` in the `Cookie` headers, if any.
pub fn cookie_values<'a>(headers: &'a [String], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .flat_map(|h| h.split(';'))
        .filter_map(|pair| {
            let (k, v) = pair.trim().split_once('=')?;
            (k == name).then_some(v)
        })
        .collect()
}

/// What a logged-in browser holds: the cookie value, and the token its forms must carry.
#[derive(Clone)]
pub struct Session {
    pub id: String,
    pub csrf: String,
}

struct Inner {
    /// The one-time login token; gone after the first successful login.
    token: Option<String>,
    session: Option<Session>,
}

/// The login token and the session it is traded for. Memory only.
pub struct Auth {
    inner: Mutex<Inner>,
}

impl Auth {
    /// A new secret (32 random bytes) and the hex token to print once.
    pub fn new() -> Result<(Auth, String)> {
        let token = random_hex(32)?;
        let auth = Auth {
            inner: Mutex::new(Inner {
                token: Some(token.clone()),
                session: None,
            }),
        };
        Ok((auth, token))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Trades the token for a session, once. A wrong token changes nothing; the right one is used
    /// up, so a second attempt (or a replayed link) fails.
    pub fn login(&self, given: &str) -> Result<Option<Session>> {
        let mut inner = self.lock();
        let ok = inner.token.as_deref().is_some_and(|t| ct_eq(t, given));
        if !ok {
            return Ok(None);
        }
        let session = Session {
            id: random_hex(32)?,
            csrf: random_hex(32)?,
        };
        inner.token = None;
        inner.session = Some(session.clone());
        Ok(Some(session))
    }

    /// The session whose id one of these cookie values carries.
    pub fn session(&self, cookies: &[&str]) -> Option<Session> {
        let inner = self.lock();
        let s = inner.session.as_ref()?;
        cookies.iter().any(|c| ct_eq(&s.id, c)).then(|| s.clone())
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
    reply
        .headers
        .push(("Referrer-Policy", "no-referrer".into()));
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
    fn finds_the_cookie_among_others() {
        let h = s(&["a=1; fbrain_session=abc; b=2", "fbrain_session=def"]);
        assert_eq!(cookie_values(&h, COOKIE), vec!["abc", "def"]);
        assert!(cookie_values(&s(&["xfbrain_session=abc"]), COOKIE).is_empty());
    }

    #[test]
    fn constant_time_compare_agrees_with_equality() {
        assert!(ct_eq("abc", "abc"));
        assert!(!ct_eq("abc", "abd"));
        assert!(!ct_eq("abc", "ab"));
        assert!(ct_eq("", ""));
    }

    #[test]
    fn token_is_64_hex_characters_and_works_once() {
        let (auth, token) = Auth::new().unwrap();
        assert_eq!(token.len(), 64);
        assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(auth.login("nope").unwrap().is_none());
        let session = auth.login(&token).unwrap().expect("first login");
        assert!(auth.login(&token).unwrap().is_none(), "token reuse");
        assert_ne!(session.id, token);
        assert_ne!(session.csrf, session.id);
        assert!(auth.session(&[&session.id]).is_some());
        assert!(auth.session(&["nope"]).is_none());
        assert!(auth.session(&[&token]).is_none());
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
    }
}
