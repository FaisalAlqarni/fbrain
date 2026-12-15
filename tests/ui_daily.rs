//! The daily screens of `fbrain ui`: inbox, review and the auto-approved digest. Tested against
//! the real binary over raw HTTP, on a temporary brain of made-up notes and proposals.
#![allow(dead_code)]
mod common;

use common::{commit_all, git, Sandbox};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::time::Duration;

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
    headers: std::collections::HashMap<String, String>,
    body: String,
}

/// A proposal file: `(id, op, target, proposed_by, rationale, body)`.
type Prop<'a> = (&'a str, &'a str, &'a str, &'a str, &'a str, &'a str);

fn yaml(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn write(brain: &std::path::Path, rel: &str, text: &str) {
    let p = brain.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn put_proposal(brain: &std::path::Path, p: &Prop, conflicts: &str) {
    let (id, op, target, by, why, body) = *p;
    write(
        brain,
        &format!("inbox/{id}.md"),
        &format!(
            "---\nop: {op}\ntarget: {}\nproposed_by: {}\nsource: {}\nrationale: {}\nconflicts: {conflicts}\nconflicts_protected: false\n---\n{body}",
            yaml(target),
            yaml(by),
            yaml("session 1"),
            yaml(why)
        ),
    );
}

/// The brain every test starts from: a git repository with a few notes (one private, one
/// protected) and the proposals given.
fn make_brain(sb: &Sandbox, config: &str, proposals: &[Prop]) -> PathBuf {
    let b = sb.root.join("brain");
    fs::create_dir_all(&b).unwrap();
    write(&b, ".fbrain.toml", &format!("name = \"uidaily\"\n{config}"));
    write(
        &b,
        "projects/shop/notes.md",
        "---\nstatus: active\n---\n# Shop notes\n\nThe shop sells tea.\nOrders ship on Monday.\nReturns take ten days.\n",
    );
    write(
        &b,
        "projects/shop/pinned.md",
        "---\nprotected: true\n---\n# Pinned rules\n\nNever ship on Sunday.\n",
    );
    write(
        &b,
        "me/salary.md",
        "---\nprivate: true\n---\n# Zebrafish payroll\n\nPrivate figures.\n",
    );
    git(&b, &["init", "-q"]);
    commit_all(&b, "init");
    for p in proposals {
        put_proposal(&b, p, "[]");
    }
    b
}

fn start_with(sb: Sandbox, brain: PathBuf) -> Ui {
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
    std::mem::forget(lines);
    let port = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|r| r.strip_suffix('/'))
        .unwrap_or_else(|| panic!("unexpected address {url}"));
    Ui {
        port: port.parse().unwrap(),
        child,
        brain,
        sb,
    }
}

fn start(config: &str, proposals: &[Prop]) -> Ui {
    let sb = Sandbox::new();
    let brain = make_brain(&sb, config, proposals);
    start_with(sb, brain)
}

fn raw(ui: &Ui, method: &str, path: &str, headers: &[(&str, String)], body: &[u8]) -> Resp {
    let mut s = TcpStream::connect(("127.0.0.1", ui.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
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

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", pct(k), pct(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn pct(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// A POST from the server's own page.
fn post(ui: &Ui, path: &str, pairs: &[(&str, &str)]) -> Resp {
    post_from(ui, path, pairs, Some(origin(ui)))
}

fn post_from(ui: &Ui, path: &str, pairs: &[(&str, &str)], from: Option<(&str, String)>) -> Resp {
    let mut h = vec![
        host(ui),
        ("Content-Type", "application/x-www-form-urlencoded".into()),
    ];
    h.extend(from);
    raw(ui, "POST", path, &h, form(pairs).as_bytes())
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

/// A page that must show hostile text only as text.
fn assert_inert(body: &str, what: &str) {
    assert_no_inline_code(body, what);
    for raw in [
        "<script>alert",
        "<img/src=x",
        "\"><img/",
        "<b>boom",
        "<iframe",
    ] {
        assert!(!body.contains(raw), "{what}: raw {raw:?} in the page");
    }
}

const P1: Prop = (
    "20261215T100000Z-shop-notes",
    "update",
    "projects/shop/notes.md",
    "claude-code",
    "Orders now ship on Tuesday.",
    "# Shop notes\n\nThe shop sells tea.\nOrders ship on Tuesday.\nReturns take ten days.\n",
);
const P2: Prop = (
    "20261215T110000Z-new-lesson",
    "add",
    "projects/shop/lessons/cache.md",
    "codex",
    "Worth keeping.",
    "# Cache lesson\n\nClear the cache after deploys.\n",
);
const P3: Prop = (
    "20261215T120000Z-salary",
    "update",
    "me/salary.md",
    "opencode",
    "A raise.",
    "# Zebrafish payroll\n\nPrivate figures, higher.\n",
);
const P4: Prop = (
    "20261215T130000Z-old-note",
    "invalidate",
    "projects/shop/notes.md",
    "claude-code",
    "Outdated.",
    "",
);

#[test]
fn the_inbox_lists_every_proposal_in_columns() {
    let ui = start("", &[P1, P2, P3, P4]);
    // A file that is not a proposal still gets a row, so it can be dealt with.
    write(&ui.brain, "inbox/20261215T090000Z-broken.md", "no frontmatter\n");
    for path in ["/", "/inbox"] {
        let r = get(&ui, path);
        assert_eq!(r.status, 200, "{path}");
        let b = &r.body;
        assert_no_inline_code(b, path);
        for (id, op, target, by) in [
            (P1.0, "update", P1.2, "claude-code"),
            (P2.0, "add", P2.2, "codex"),
            (P3.0, "update", P3.2, "opencode"),
            (P4.0, "invalidate", P4.2, "claude-code"),
        ] {
            assert!(b.contains(&format!("href=\"/review/{id}\"")), "{id}");
            assert!(b.contains(&format!("<span class=\"op {op}\">{op}</span>")), "{op}");
            assert!(b.contains(&format!("<code>{target}</code>")), "{target}");
            assert!(b.contains(&format!("<span class=\"c-by\">{by}</span>")), "{by}");
        }
        // Titles: the proposal's own heading, else the note's.
        assert!(b.contains("<b>Cache lesson</b>") && b.contains("<b>Shop notes</b>"));
        // Oldest first, by id.
        let order: Vec<usize> = [
            "20261215T090000Z-broken",
            P1.0,
            P2.0,
            P3.0,
            P4.0,
        ]
        .iter()
        .map(|id| b.find(&format!("/review/{id}")).unwrap())
        .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
        assert!(b.contains("<span class=\"op bad\">unreadable</span>"));
        assert!(b.contains("no proposal frontmatter"));
        // The private note is marked, the others are not.
        assert_eq!(b.matches("tag private").count(), 1, "{b}");
        assert!(b.contains("<span class=\"n need\">5</span>"));
    }
}

#[test]
fn the_row_of_a_proposal_for_a_protected_note_says_so_and_a_similar_note_gives_a_score() {
    let ui = start("", &[]);
    put_proposal(
        &ui.brain,
        &(
            "20261215T100000Z-pinned",
            "update",
            "projects/shop/pinned.md",
            "codex",
            "r",
            "# Pinned rules\n\nShip on Sunday.\n",
        ),
        "[{path: projects/shop/notes.md, score: 0.91, protected: false}, {path: me/salary.md, score: 0.5, protected: false}]",
    );
    let b = get(&ui, "/").body;
    assert!(b.contains("tag prot\">protected"), "{b}");
    assert!(b.contains("<span class=\"hi\">0.91</span>"), "{b}");
    // A similar private note makes the proposal private too.
    assert!(b.contains("tag private"), "{b}");
}

#[test]
fn an_empty_inbox_says_what_agents_send_and_how() {
    let ui = start("", &[]);
    let b = get(&ui, "/").body;
    assert!(b.contains("Nothing is waiting"), "{b}");
    assert!(b.contains("<code>fbrain propose</code>"), "{b}");
    assert!(!b.contains("class=\"queue\""));
    assert_no_inline_code(&b, "empty inbox");
}

#[test]
fn hostile_text_in_a_proposal_is_shown_as_text_in_the_inbox() {
    let hostile = "<script>alert(1)</script>";
    let ui = start("", &[]);
    put_proposal(
        &ui.brain,
        &(
            "20261215T100000Z-x",
            "add",
            "a\"><img/src=x/onerror=alert(1)>.md",
            "<b>boom</b>\"",
            "<script>alert(1)</script>",
            &format!("# {hostile}\n\n<b>boom</b>\n"),
        ),
        "[]",
    );
    let b = get(&ui, "/").body;
    assert!(b.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{b}");
    assert!(b.contains("&lt;img/src=x/onerror=alert(1)&gt;.md"), "{b}");
    assert_inert(&b, "inbox");
}
