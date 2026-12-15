//! `fbrain ui` has no login. What it keeps is the invisible part: it listens on 127.0.0.1 only,
//! answers only to its own Host, takes a write only from its own pages (Origin), and sends the
//! security headers on every response. Tested against the real binary.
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
    fs::create_dir_all(b.join("inbox")).unwrap();
    for (id, op, target) in [
        ("p-1", "update", "notes/salary.md"),
        ("p-2", "add", "notes/new.md"),
    ] {
        fs::write(
            b.join(format!("inbox/{id}.md")),
            format!("---\nop: {op}\ntarget: {target}\nproposed_by: agent\nsource: test\nrationale: tidy\nconflicts: []\nconflicts_protected: false\n---\nBody.\n"),
        )
        .unwrap();
    }
    b
}

fn start() -> Ui {
    let sb = Sandbox::new();
    let brain = brain(&sb);
    let mut child = sb
        .std_cmd()
        .arg("--brain")
        .arg(&brain)
        .args(["ui", "--no-open", "--port", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let url = loop {
        let line = lines
            .next()
            .expect("fbrain ui exited before printing its address")
            .unwrap();
        if let Some(u) = line.strip_prefix("fbrain ui: ") {
            break u.to_string();
        }
    };
    // The pipe stays open (and unread) for the life of the child; it prints nothing more.
    std::mem::forget(lines);
    let port = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|r| r.strip_suffix('/'))
        .unwrap_or_else(|| panic!("unexpected address {url}"));
    assert!(!url.contains('?'), "the address carries no secret: {url}");
    Ui {
        port: port.parse().unwrap(),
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

fn get(ui: &Ui, path: &str) -> Resp {
    raw(ui, "GET", path, &[host(ui)], b"")
}

fn post_theme(ui: &Ui, extra: &[(&str, String)], body: &str) -> Resp {
    let mut h = vec![
        host(ui),
        ("Content-Type", "application/x-www-form-urlencoded".into()),
    ];
    h.extend(extra.iter().cloned());
    raw(ui, "POST", "/settings/theme", &h, body.as_bytes())
}

fn assert_hardened(r: &Resp, what: &str) {
    let h = |k: &str| r.headers.get(k).map(String::as_str);
    assert_eq!(h("content-security-policy"), Some(CSP), "{what}");
    assert_eq!(h("x-content-type-options"), Some("nosniff"), "{what}");
    assert_eq!(h("referrer-policy"), Some("same-origin"), "{what}");
    assert_eq!(h("cache-control"), Some("no-store"), "{what}");
    assert!(
        r.headers.keys().all(|k| !k.starts_with("access-control-")),
        "{what}: CORS header present"
    );
}

/// No script without a `src`, no `<style>`, no `style=` and no `on...=` handler: the CSP would
/// block each of them, so a page that has one is broken.
fn assert_no_inline_code(body: &str, what: &str) {
    let lower = body.to_ascii_lowercase();
    assert!(!lower.contains("<style"), "{what}: <style>");
    assert!(!lower.contains("style="), "{what}: style=");
    let mut rest = lower.as_str();
    while let Some(i) = rest.find("<script") {
        let tag_end = rest[i..].find('>').expect("unclosed <script") + i;
        assert!(
            rest[i..tag_end].contains(" src=\""),
            "{what}: inline <script>"
        );
        rest = &rest[tag_end..];
    }
    for (i, _) in lower.match_indices(" on") {
        let name: String = lower[i + 1..]
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect();
        assert!(
            !(name.len() > 2 && lower[i + 1 + name.len()..].starts_with('=')),
            "{what}: {name}= handler"
        );
    }
}

#[test]
fn the_checker_catches_inline_code() {
    for bad in [
        "<script>alert(1)</script>",
        "<SCRIPT>x</SCRIPT>",
        "<script type=\"module\">x</script>",
        "<style>a{}</style>",
        "<p style=\"color:red\">x</p>",
        "<a onclick=\"x()\">x</a>",
    ] {
        assert!(
            std::panic::catch_unwind(|| assert_no_inline_code(bad, "t")).is_err(),
            "{bad}"
        );
    }
    assert_no_inline_code("<script src=\"/a.js\" defer></script><p>x</p>", "ok");
}

#[test]
fn the_address_has_no_secret_and_pages_open_without_a_login() {
    let ui = start();
    for path in [
        "/",
        "/auto",
        "/notes",
        "/search",
        "/health",
        "/stats",
        "/settings",
    ] {
        let r = get(&ui, path);
        assert_eq!(r.status, 200, "{path}");
        assert!(r.headers["content-type"].starts_with("text/html"));
        assert_hardened(&r, path);
        assert_no_inline_code(&r.body, path);
    }
    assert_eq!(get(&ui, "/nothing").status, 404);
}

#[test]
fn a_foreign_host_is_refused() {
    let ui = start();
    for bad in [
        "evil.example",
        "evil.example:80",
        "127.0.0.1",
        "localhost",
        "127.0.0.1.evil.example",
    ] {
        for path in ["/", "/assets/app.css", "/settings/theme"] {
            let r = raw(&ui, "GET", path, &[("Host", bad.into())], b"");
            assert_eq!(r.status, 421, "{bad} {path}");
            assert_hardened(&r, bad);
        }
    }
    let wrong_port = format!("127.0.0.1:{}", ui.port.wrapping_add(1));
    assert_eq!(
        raw(&ui, "GET", "/", &[("Host", wrong_port)], b"").status,
        421
    );
    // `localhost` with the right port is the same machine.
    let ok = raw(
        &ui,
        "GET",
        "/",
        &[("Host", format!("localhost:{}", ui.port))],
        b"",
    );
    assert_eq!(ok.status, 200);
    // A foreign Host cannot write either.
    let r = raw(
        &ui,
        "POST",
        "/settings/theme",
        &[
            ("Host", "evil.example".into()),
            origin(&ui),
            ("Content-Type", "application/x-www-form-urlencoded".into()),
        ],
        b"theme=dark",
    );
    assert_eq!(r.status, 421);
    assert!(!ui.sb.root.join("cache/ui-theme").exists());
}

#[test]
fn it_listens_on_127_0_0_1_only() {
    let ui = start();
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
fn the_theme_saves_from_our_own_origin() {
    let ui = start();
    let r = post_theme(&ui, &[origin(&ui)], "theme=dark");
    assert_eq!(r.status, 303);
    assert_eq!(r.headers["location"], "/settings");
    assert_hardened(&r, "303");
    // In the cache folder, not in the brain.
    assert_eq!(
        fs::read_to_string(ui.sb.root.join("cache/ui-theme")).unwrap(),
        "dark"
    );
    assert!(!ui.brain.join("ui-theme").exists());
    let page = get(&ui, "/settings");
    assert!(
        page.body.contains("value=\"dark\" checked"),
        "{}",
        page.body
    );
    assert!(page
        .body
        .contains("<html lang=\"en\" class=\"theme-dark\">"));
    // The same through `localhost`, which is also ours.
    let r = post_theme(
        &ui,
        &[("Origin", format!("http://localhost:{}", ui.port))],
        "theme=light",
    );
    assert_eq!(r.status, 303);
    // An unknown value is refused.
    assert_eq!(post_theme(&ui, &[origin(&ui)], "theme=purple").status, 400);
    assert_eq!(post_theme(&ui, &[origin(&ui)], "").status, 400);
}

#[test]
fn a_write_needs_our_own_origin() {
    let ui = start();
    // No Origin at all.
    assert_eq!(post_theme(&ui, &[], "theme=light").status, 403);
    for bad in [
        "http://evil.example".to_string(),
        "null".to_string(),
        format!("https://127.0.0.1:{}", ui.port),
        format!("http://127.0.0.1:{}", ui.port.wrapping_add(1)),
        format!("http://127.0.0.1:{}.evil.example", ui.port),
    ] {
        let r = post_theme(&ui, &[("Origin", bad.clone())], "theme=light");
        assert_eq!(r.status, 403, "{bad}");
        assert_hardened(&r, &bad);
    }
    assert!(!ui.sb.root.join("cache/ui-theme").exists());
}

#[test]
fn the_write_route_takes_only_a_post() {
    let ui = start();
    let r = get(&ui, "/settings/theme?theme=dark");
    assert_eq!(r.status, 405);
    assert_eq!(r.headers["allow"], "POST");
    assert_hardened(&r, "405");
    assert!(!ui.sb.root.join("cache/ui-theme").exists());
    let r = raw(&ui, "POST", "/", &[host(&ui), origin(&ui)], b"x=1");
    assert_eq!(r.status, 405);
}

#[test]
fn a_big_body_is_refused() {
    let ui = start();
    let mut body = b"theme=dark&pad=".to_vec();
    body.resize(2 * 1024 * 1024, b'a');
    let r = post_theme(&ui, &[origin(&ui)], &String::from_utf8(body).unwrap());
    assert_eq!(r.status, 413);
    assert!(!ui.sb.root.join("cache/ui-theme").exists());
}

#[test]
fn every_kind_of_response_carries_the_security_headers() {
    let ui = start();
    for p in ["/assets/app.css", "/assets/app.js", "/assets/icon.svg"] {
        let r = get(&ui, p);
        assert_eq!(r.status, 200, "{p}");
        assert!(!r.body.is_empty());
        assert_hardened(&r, p);
    }
    assert_hardened(&get(&ui, "/nothing"), "404");
    assert_hardened(&get(&ui, "/settings/theme"), "405");
    assert_hardened(
        &raw(&ui, "GET", "/", &[("Host", "evil.example".into())], b""),
        "421",
    );
    assert_hardened(&post_theme(&ui, &[], "theme=dark"), "403");
    let head = raw(&ui, "HEAD", "/", &[host(&ui)], b"");
    assert_eq!(head.status, 200);
    assert_hardened(&head, "HEAD");
}

#[test]
fn assets_come_from_a_fixed_list() {
    let ui = start();
    for p in [
        "/assets/../Cargo.toml",
        "/assets/%2e%2e/Cargo.toml",
        "/assets/",
        "/assets/app.css/",
        "/assets/other.css",
        "/src/ui/mod.rs",
        "//etc/passwd",
    ] {
        let r = get(&ui, p);
        assert_eq!(r.status, 404, "{p}");
        assert!(
            !r.body.contains("[package]") && !r.body.contains("root:"),
            "{p}"
        );
    }
    let css = get(&ui, "/assets/app.css?v=1");
    assert_eq!(css.status, 200);
    assert!(css.headers["content-type"].starts_with("text/css"));
}

#[test]
fn the_rail_shows_every_proposal_and_every_note() {
    let ui = start();
    let page = get(&ui, "/").body;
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
    assert!(page.contains("<a class=\"skip\" href=\"#main\">"));
    assert!(page.contains("brain: uitest"));
    // Both proposals count, including the one about the private note.
    assert!(page.contains("<span class=\"n need\">2</span>"), "{page}");
    assert!(!page.contains("Read-only"));
}

#[test]
fn an_ordinary_http_client_can_read_and_save() {
    let ui = start();
    let base = format!("http://127.0.0.1:{}", ui.port);
    let agent = ureq::AgentBuilder::new().redirects(0).build();
    let page = agent.get(&format!("{base}/")).call().unwrap();
    assert_eq!(page.status(), 200);
    assert_eq!(page.header("content-security-policy"), Some(CSP));
    assert_eq!(page.header("referrer-policy"), Some("same-origin"));
    assert!(page.into_string().unwrap().contains("Inbox"));
    let saved = agent
        .post(&format!("{base}/settings/theme"))
        .set("Origin", &base)
        .send_form(&[("theme", "dark")])
        .unwrap();
    assert_eq!(saved.status(), 303);
    match agent
        .post(&format!("{base}/settings/theme"))
        .set("Origin", "http://evil.example")
        .send_form(&[("theme", "light")])
    {
        Err(ureq::Error::Status(403, _)) => {}
        other => panic!("{:?}", other.map(|r| r.status())),
    }
}
