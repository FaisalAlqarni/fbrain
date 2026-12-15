//! `fbrain ui` is a web server on the owner's machine, so every rule that keeps other people (and
//! other websites) out is tested against the real binary: the login link, the session cookie,
//! Host, Origin, the CSRF token, read-only mode and the response headers.
mod common;

use common::Sandbox;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::time::Duration;

const CSP: &str = "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' data:; font-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

struct Ui {
    child: Child,
    port: u16,
    token: String,
    brain: PathBuf,
    sb: Sandbox,
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Resp {
    status: u16,
    headers: HashMap<String, String>,
    body: String,
}

fn brain(sb: &Sandbox) -> PathBuf {
    let b = sb.root.join("brain");
    fs::create_dir_all(b.join("notes")).unwrap();
    fs::write(b.join(".fbrain.toml"), "name = \"uitest\"\n").unwrap();
    fs::write(
        b.join("notes/open.md"),
        "---\nstatus: active\n---\n# Open note\n\nNothing secret here.\n",
    )
    .unwrap();
    fs::write(
        b.join("notes/salary.md"),
        "---\nprivate: true\nstatus: active\n---\n# Zebrafish payroll\n\nPrivate figures.\n",
    )
    .unwrap();
    // A pending proposal about the private note.
    fs::create_dir_all(b.join("inbox")).unwrap();
    fs::write(
        b.join("inbox/p-1.md"),
        "---\nop: update\ntarget: notes/salary.md\nproposed_by: agent\nsource: test\nrationale: tidy\nconflicts: []\nconflicts_protected: false\n---\nZebrafish payroll update.\n",
    )
    .unwrap();
    // And one the non-owner may know about.
    fs::write(
        b.join("inbox/p-2.md"),
        "---
op: add
target: notes/new.md
proposed_by: agent
source: test
rationale: new
conflicts: []
conflicts_protected: false
---
# New note

Body.
",
    )
    .unwrap();
    b
}

fn start(owner: bool) -> Ui {
    let sb = Sandbox::new();
    let brain = brain(&sb);
    let mut cmd = sb.std_cmd();
    cmd.arg("--brain")
        .arg(&brain)
        .args(["ui", "--no-open", "--port", "0"]);
    if owner {
        cmd.arg("--yes-i-am-faisal");
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut mode = String::new();
    let url = loop {
        let line = lines
            .next()
            .expect("fbrain ui exited before printing a link")
            .unwrap();
        if line.starts_with("http://") {
            break line;
        }
        mode.push_str(&line);
    };
    assert!(
        mode.contains(if owner { "owner" } else { "read-only" }),
        "{mode}"
    );
    // The pipe stays open (and unread) for the life of the child; it prints nothing more.
    std::mem::forget(lines);
    let rest = url.strip_prefix("http://127.0.0.1:").expect(&url);
    let (port, token) = rest.split_once("/login?t=").expect(&url);
    Ui {
        port: port.parse().unwrap(),
        token: token.to_string(),
        child,
        brain,
        sb,
    }
}

/// One raw HTTP/1.1 request with exactly the headers given (so Host and Origin can be anything).
fn raw(ui: &Ui, method: &str, path: &str, headers: &[(&str, String)], body: &[u8]) -> Resp {
    let mut s = TcpStream::connect(("127.0.0.1", ui.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    // The server may answer and close before a large body is sent; that is not an error here.
    let _ = s.write_all(req.as_bytes());
    let _ = s.write_all(body);
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("no HTTP response to {method} {path}: {text:?}"));
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    Resp {
        status,
        headers,
        body: body.to_string(),
    }
}

fn host(ui: &Ui) -> (&'static str, String) {
    ("Host", format!("127.0.0.1:{}", ui.port))
}

fn origin(ui: &Ui) -> (&'static str, String) {
    ("Origin", format!("http://127.0.0.1:{}", ui.port))
}

/// GET with the right Host, and a cookie if given.
fn get(ui: &Ui, path: &str, cookie: Option<&str>) -> Resp {
    let mut h = vec![host(ui)];
    if let Some(c) = cookie {
        h.push(("Cookie", format!("fbrain_session={c}")));
    }
    raw(ui, "GET", path, &h, b"")
}

/// Logs in with the printed token; returns the session cookie value.
fn login(ui: &Ui) -> String {
    let r = get(ui, &format!("/login?t={}", ui.token), None);
    assert_eq!(r.status, 303, "{}", r.body);
    assert_eq!(r.headers["location"], "/");
    let set = &r.headers["set-cookie"];
    let (pair, attrs) = set.split_once(';').unwrap();
    for a in ["HttpOnly", "SameSite=Strict", "Path=/"] {
        assert!(attrs.contains(a), "{set}");
    }
    assert!(!set.contains("Domain"), "{set}");
    let id = pair.strip_prefix("fbrain_session=").expect(set);
    assert_ne!(id, ui.token, "the cookie must not be the login token");
    assert!(id.len() >= 32);
    id.to_string()
}

/// The page's CSRF token, read from the settings form.
fn csrf(ui: &Ui, cookie: &str) -> String {
    let r = get(ui, "/settings", Some(cookie));
    assert_eq!(r.status, 200);
    let after = r
        .body
        .split("name=\"csrf\" value=\"")
        .nth(1)
        .expect(&r.body);
    after.split('"').next().unwrap().to_string()
}

fn post_theme(ui: &Ui, cookie: &str, extra: &[(&str, String)], body: &str) -> Resp {
    let mut h = vec![
        host(ui),
        ("Cookie", format!("fbrain_session={cookie}")),
        ("Content-Type", "application/x-www-form-urlencoded".into()),
    ];
    h.extend(extra.iter().cloned());
    raw(ui, "POST", "/settings/theme", &h, body.as_bytes())
}

fn assert_hardened(r: &Resp, what: &str) {
    assert_eq!(
        r.headers.get("content-security-policy").map(String::as_str),
        Some(CSP),
        "{what}"
    );
    assert_eq!(
        r.headers.get("x-content-type-options").map(String::as_str),
        Some("nosniff"),
        "{what}"
    );
    assert_eq!(
        r.headers.get("referrer-policy").map(String::as_str),
        Some("no-referrer"),
        "{what}"
    );
    assert_eq!(
        r.headers.get("cache-control").map(String::as_str),
        Some("no-store"),
        "{what}"
    );
    assert!(
        r.headers.keys().all(|k| !k.starts_with("access-control-")),
        "{what}: CORS header present"
    );
}

#[test]
fn without_the_cookie_every_page_is_401() {
    let ui = start(true);
    for path in [
        "/",
        "/auto",
        "/notes",
        "/search",
        "/health",
        "/stats",
        "/settings",
        "/nothing",
    ] {
        let r = get(&ui, path, None);
        assert_eq!(r.status, 401, "{path}");
        assert!(r.body.contains("link printed in your terminal"), "{path}");
    }
    // A cookie that is not ours, and the login token used as a cookie, are no better.
    assert_eq!(get(&ui, "/", Some("0123456789abcdef")).status, 401);
    assert_eq!(get(&ui, "/", Some(ui.token.as_str())).status, 401);
    let r = raw(
        &ui,
        "POST",
        "/settings/theme",
        &[host(&ui), origin(&ui)],
        b"theme=dark",
    );
    assert_eq!(r.status, 401);
}

#[test]
fn a_wrong_token_is_refused_and_does_not_use_up_the_link() {
    let ui = start(true);
    for path in [
        "/login",
        "/login?t=",
        "/login?t=wrong",
        "/login?t=0000000000000000000000000000000000000000000000000000000000000000",
    ] {
        let r = get(&ui, path, None);
        assert_eq!(r.status, 403, "{path}");
        assert!(!r.headers.contains_key("set-cookie"), "{path}");
    }
    let r = get(&ui, "/login?t=wrong", None);
    assert!(!r.body.contains(&ui.token));
    // The real link still works afterwards.
    login(&ui);
}

#[test]
fn the_link_works_once() {
    let ui = start(true);
    let cookie = login(&ui);
    let again = get(&ui, &format!("/login?t={}", ui.token), None);
    assert_eq!(again.status, 403);
    assert!(!again.headers.contains_key("set-cookie"));
    // The first session is not affected.
    assert_eq!(get(&ui, "/", Some(&cookie)).status, 200);
}

#[test]
fn a_foreign_host_is_refused() {
    let ui = start(true);
    let cookie = login(&ui);
    let ck = ("Cookie", format!("fbrain_session={cookie}"));
    for bad in [
        "evil.example",
        "evil.example:80",
        "127.0.0.1",
        "localhost",
        "127.0.0.1.evil.example",
    ] {
        for path in ["/", "/assets/app.css", "/login?t=x"] {
            let r = raw(&ui, "GET", path, &[("Host", bad.into()), ck.clone()], b"");
            assert_eq!(r.status, 421, "{bad} {path}");
            assert_hardened(&r, bad);
        }
    }
    let wrong_port = format!("127.0.0.1:{}", ui.port.wrapping_add(1));
    assert_eq!(
        raw(&ui, "GET", "/", &[("Host", wrong_port), ck.clone()], b"").status,
        421
    );
    let none = raw(&ui, "GET", "/", std::slice::from_ref(&ck), b"");
    assert!(none.status == 421 || none.status == 400, "{}", none.status);
    // `localhost` with the right port is the same machine.
    let ok = raw(
        &ui,
        "GET",
        "/",
        &[("Host", format!("localhost:{}", ui.port)), ck],
        b"",
    );
    assert_eq!(ok.status, 200);
}

#[test]
fn a_foreign_host_does_not_use_up_the_link() {
    let ui = start(true);
    let r = raw(
        &ui,
        "GET",
        &format!("/login?t={}", ui.token),
        &[("Host", "evil.example".into())],
        b"",
    );
    assert_eq!(r.status, 421);
    login(&ui);
}

#[test]
fn it_listens_on_127_0_0_1_only() {
    let ui = start(true);
    TcpStream::connect(("127.0.0.1", ui.port)).unwrap();
    assert!(
        TcpStream::connect(("::1", ui.port)).is_err(),
        "listening on IPv6"
    );
    // Another loopback address would answer if the server were bound to 0.0.0.0.
    #[cfg(target_os = "linux")]
    assert!(
        TcpStream::connect(("127.0.0.2", ui.port)).is_err(),
        "listening on every address"
    );
    // The machine's own non-loopback address, when it has one.
    if let Some(ip) = UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| s.connect("192.0.2.1:9").map(|_| s))
        .and_then(|s| s.local_addr())
        .ok()
        .map(|a| a.ip())
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
    {
        assert!(
            TcpStream::connect((ip, ui.port)).is_err(),
            "reachable on {ip}"
        );
    }
}

#[test]
fn a_write_needs_the_csrf_token() {
    let ui = start(true);
    let cookie = login(&ui);
    let token = csrf(&ui, &cookie);
    assert_eq!(token.len(), 64);
    let o = [origin(&ui)];
    for body in [
        "theme=dark",
        "csrf=&theme=dark",
        "csrf=wrong&theme=dark",
        "theme=dark&csrf=0",
    ] {
        let r = post_theme(&ui, &cookie, &o, body);
        assert_eq!(r.status, 403, "{body}");
        assert_hardened(&r, body);
    }
    assert!(
        !ui.sb.root.join("cache/ui-theme").exists(),
        "nothing was saved"
    );
    // The login token is not the CSRF token.
    let r = post_theme(&ui, &cookie, &o, &format!("csrf={}&theme=dark", ui.token));
    assert_eq!(r.status, 403);
    // The right one saves, in the cache folder and not in the brain.
    let r = post_theme(&ui, &cookie, &o, &format!("csrf={token}&theme=dark"));
    assert_eq!(r.status, 303);
    assert_eq!(r.headers["location"], "/settings");
    assert_eq!(
        fs::read_to_string(ui.sb.root.join("cache/ui-theme")).unwrap(),
        "dark"
    );
    assert!(!ui.brain.join("ui-theme").exists());
    let page = get(&ui, "/settings", Some(&cookie));
    assert!(
        page.body.contains("value=\"dark\" checked"),
        "{}",
        page.body
    );
    // An unknown value is refused even with the token.
    let r = post_theme(&ui, &cookie, &o, &format!("csrf={token}&theme=purple"));
    assert_eq!(r.status, 400);
}

#[test]
fn a_write_needs_the_cookie_as_well_as_the_token() {
    let ui = start(true);
    let cookie = login(&ui);
    let token = csrf(&ui, &cookie);
    let r = raw(
        &ui,
        "POST",
        "/settings/theme",
        &[
            host(&ui),
            origin(&ui),
            ("Content-Type", "application/x-www-form-urlencoded".into()),
        ],
        format!("csrf={token}&theme=dark").as_bytes(),
    );
    assert_eq!(r.status, 401);
}

#[test]
fn a_write_needs_our_own_origin() {
    let ui = start(true);
    let cookie = login(&ui);
    let token = csrf(&ui, &cookie);
    let body = format!("csrf={token}&theme=light");
    // No Origin at all.
    assert_eq!(post_theme(&ui, &cookie, &[], &body).status, 403);
    for bad in [
        "http://evil.example".to_string(),
        "null".to_string(),
        "https://127.0.0.1:".to_string() + &ui.port.to_string(),
        format!("http://127.0.0.1:{}", ui.port.wrapping_add(1)),
        format!("http://127.0.0.1:{}.evil.example", ui.port),
    ] {
        let r = post_theme(&ui, &cookie, &[("Origin", bad.clone())], &body);
        assert_eq!(r.status, 403, "{bad}");
    }
    assert!(!ui.sb.root.join("cache/ui-theme").exists());
    let r = post_theme(
        &ui,
        &cookie,
        &[("Origin", format!("http://localhost:{}", ui.port))],
        &body,
    );
    assert_eq!(r.status, 303);
}

#[test]
fn a_write_route_does_not_answer_a_get() {
    let ui = start(true);
    let cookie = login(&ui);
    let r = get(&ui, "/settings/theme?csrf=x&theme=dark", Some(&cookie));
    assert_eq!(r.status, 405);
    assert_eq!(r.headers["allow"], "POST");
    assert_hardened(&r, "405");
    assert!(!ui.sb.root.join("cache/ui-theme").exists());
    // Other methods, and writes to pages that take none.
    for m in ["PUT", "DELETE", "PATCH"] {
        let r = raw(
            &ui,
            m,
            "/settings/theme",
            &[host(&ui), ("Cookie", format!("fbrain_session={cookie}"))],
            b"",
        );
        assert_eq!(r.status, 405, "{m}");
    }
    let r = post_theme(&ui, &cookie, &[origin(&ui)], "x=1");
    assert_eq!(r.status, 403);
    let r = raw(
        &ui,
        "POST",
        "/",
        &[
            host(&ui),
            origin(&ui),
            ("Cookie", format!("fbrain_session={cookie}")),
        ],
        b"x=1",
    );
    assert_eq!(r.status, 405);
}

#[test]
fn a_big_body_is_refused() {
    let ui = start(true);
    let cookie = login(&ui);
    let token = csrf(&ui, &cookie);
    let mut body = format!("csrf={token}&theme=dark&pad=").into_bytes();
    body.resize(2 * 1024 * 1024, b'a');
    let r = post_theme(
        &ui,
        &cookie,
        &[origin(&ui)],
        &String::from_utf8(body).unwrap(),
    );
    assert_eq!(r.status, 413);
    assert!(!ui.sb.root.join("cache/ui-theme").exists());
}

#[test]
fn started_without_a_terminal_it_is_read_only() {
    // No `--yes-i-am-faisal` and stdin is not a terminal.
    let ui = start(false);
    let cookie = login(&ui);
    // No page offers a write.
    let settings = get(&ui, "/settings", Some(&cookie));
    assert_eq!(settings.status, 200);
    assert!(!settings.body.contains("<form"), "{}", settings.body);
    assert!(!settings.body.contains("name=\"csrf\""));
    // The write route refuses, even for a request that is otherwise perfect.
    let zeros = "0".repeat(64);
    for token in ["", zeros.as_str()] {
        let r = post_theme(
            &ui,
            &cookie,
            &[origin(&ui)],
            &format!("csrf={token}&theme=dark"),
        );
        assert_eq!(r.status, 403);
        assert!(r.body.contains("Read-only"), "{}", r.body);
    }
    assert!(!ui.sb.root.join("cache/ui-theme").exists());
    // A private note's title and path appear nowhere.
    for path in [
        "/",
        "/auto",
        "/notes",
        "/search",
        "/health",
        "/stats",
        "/settings",
        "/nothing",
        "/login?t=x",
    ] {
        let r = get(&ui, path, Some(&cookie));
        let lower = r.body.to_lowercase();
        for secret in ["zebrafish", "payroll", "salary", "private figures"] {
            assert!(!lower.contains(secret), "{path} shows {secret}");
        }
    }
}

#[test]
fn every_kind_of_response_carries_the_security_headers() {
    let ui = start(true);
    let none = get(&ui, "/", None);
    assert_eq!(none.status, 401);
    assert_hardened(&none, "401");
    let bad_login = get(&ui, "/login?t=x", None);
    assert_eq!(bad_login.status, 403);
    assert_hardened(&bad_login, "bad login");
    for p in ["/assets/app.css", "/assets/app.js", "/assets/icon.svg"] {
        let r = get(&ui, p, None);
        assert_eq!(r.status, 200, "{p}");
        assert!(!r.body.is_empty());
        assert_hardened(&r, p);
    }
    let wrong_host = raw(&ui, "GET", "/", &[("Host", "evil.example".into())], b"");
    assert_hardened(&wrong_host, "421");

    let cookie = login(&ui);
    let ok_login = raw(
        &ui,
        "GET",
        &format!("/login?t={}", ui.token),
        &[host(&ui)],
        b"",
    );
    assert_hardened(&ok_login, "used login");
    for p in [
        "/",
        "/auto",
        "/notes",
        "/search",
        "/health",
        "/stats",
        "/settings",
    ] {
        let r = get(&ui, p, Some(&cookie));
        assert_eq!(r.status, 200, "{p}");
        assert!(r.headers["content-type"].starts_with("text/html"));
        assert_hardened(&r, p);
        // The CSP forbids inline script and style, so none may be written.
        assert!(!r.body.contains("<style"), "{p}");
        assert!(!r.body.contains(" style="), "{p}");
        assert!(!r.body.contains(" onclick="), "{p}");
        assert!(
            r.body
                .matches("<script")
                .all(|_| r.body.contains("<script src=\"/assets/app.js\"")),
            "{p}"
        );
    }
    assert_hardened(&get(&ui, "/nothing", Some(&cookie)), "404");
    assert_hardened(&get(&ui, "/settings/theme", Some(&cookie)), "405");
    let refused = post_theme(&ui, &cookie, &[], "theme=dark");
    assert_eq!(refused.status, 403);
    assert_hardened(&refused, "403");
    let token = csrf(&ui, &cookie);
    let saved = post_theme(
        &ui,
        &cookie,
        &[origin(&ui)],
        &format!("csrf={token}&theme=light"),
    );
    assert_eq!(saved.status, 303);
    assert_hardened(&saved, "303");
    let head = raw(
        &ui,
        "HEAD",
        "/",
        &[host(&ui), ("Cookie", format!("fbrain_session={cookie}"))],
        b"",
    );
    assert_eq!(head.status, 200);
    assert_hardened(&head, "HEAD");
}

#[test]
fn assets_come_from_a_fixed_list() {
    let ui = start(true);
    let cookie = login(&ui);
    for p in [
        "/assets/../Cargo.toml",
        "/assets/%2e%2e/Cargo.toml",
        "/assets/",
        "/assets/app.css/",
        "/assets/other.css",
        "/src/ui/mod.rs",
        "//etc/passwd",
    ] {
        for c in [None, Some(cookie.as_str())] {
            let r = get(&ui, p, c);
            assert!(r.status == 401 || r.status == 404, "{p} -> {}", r.status);
            assert!(
                !r.body.contains("[package]") && !r.body.contains("root:"),
                "{p}"
            );
        }
    }
    let css = get(&ui, "/assets/app.css?v=1", None);
    assert_eq!(css.status, 200);
    assert!(css.headers["content-type"].starts_with("text/css"));
}

#[test]
fn an_ordinary_http_client_can_log_in_and_read() {
    let ui = start(true);
    let base = format!("http://127.0.0.1:{}", ui.port);
    let agent = ureq::AgentBuilder::new().redirects(0).build();
    let r = agent
        .get(&format!("{base}/login?t={}", ui.token))
        .call()
        .unwrap();
    assert_eq!(r.status(), 303);
    let cookie = r
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let page = agent
        .get(&format!("{base}/"))
        .set("Cookie", &cookie)
        .call()
        .unwrap();
    assert_eq!(page.status(), 200);
    assert_eq!(page.header("content-security-policy"), Some(CSP));
    assert!(page.into_string().unwrap().contains("Inbox"));
    match agent.get(&format!("{base}/")).call() {
        Err(ureq::Error::Status(401, _)) => {}
        other => panic!("{:?}", other.map(|r| r.status())),
    }
}

#[test]
fn the_shell_has_the_rail_with_real_counts() {
    let owner = start(true);
    let cookie = login(&owner);
    let page = get(&owner, "/", Some(&cookie)).body;
    for label in [
        "Inbox",
        "Auto-approved",
        "Notes",
        "Search",
        "Health",
        "Stats",
        "Settings",
    ] {
        assert!(page.contains(&format!("<span>{label}</span>")), "{label}");
    }
    assert!(
        page.contains("class=\"nav on\" aria-current=\"page\" href=\"/\"")
            || page.contains("<a class=\"nav on\" aria-current=\"page\" href=\"/\">")
    );
    assert!(page.contains("<a class=\"skip\" href=\"#main\">"));
    assert!(page.contains("brain: uitest"));
    assert!(page.contains("index: "));
    // Both proposals count for the owner, with the "needs you" badge.
    assert!(page.contains("<span class=\"n need\">2</span>"), "{page}");
    assert!(!page.contains("Read-only"));
    // The saved theme is a class on <html>; the system default has none.
    assert!(!page.contains("class=\"theme-"));
    let token = csrf(&owner, &cookie);
    let r = post_theme(
        &owner,
        &cookie,
        &[origin(&owner)],
        &format!("csrf={token}&theme=dark"),
    );
    assert_eq!(r.status, 303);
    assert!(get(&owner, "/settings", Some(&cookie))
        .body
        .contains("<html lang=\"en\" class=\"theme-dark\">"));
}

#[test]
fn read_only_shows_the_banner_and_hides_what_is_private() {
    let ui = start(false);
    let cookie = login(&ui);
    for path in [
        "/",
        "/auto",
        "/notes",
        "/search",
        "/health",
        "/stats",
        "/settings",
    ] {
        let page = get(&ui, path, Some(&cookie)).body;
        assert!(
            page.contains(
                "Read-only: started without your terminal. Approve, edit and settings are off."
            ),
            "{path}"
        );
    }
    // The proposal about the private note is not counted: one of the two is.
    let page = get(&ui, "/", Some(&cookie)).body;
    assert!(page.contains("<span class=\"n need\">1</span>"), "{page}");
}
