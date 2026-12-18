//! The daily screens of `fbrain ui`: inbox, review and the auto-approved digest. Tested against
//! the real binary over raw HTTP, on a temporary brain of made-up notes and proposals.
mod common;

use common::{commit_all, git, Sandbox};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::time::Duration;

/// A file name hostile as HTML; `<` and `>` are not allowed in Windows file names, so there it
/// carries `&`. `HOSTILE_NAME_ESCAPED` is how a page must show it.
const HOSTILE_NAME: &str = if cfg!(windows) {
    "a&img-src=x.md"
} else {
    "a<img-src=x>.md"
};
const HOSTILE_NAME_ESCAPED: &str = if cfg!(windows) {
    "a&amp;img-src=x"
} else {
    "a&lt;img-src=x&gt;"
};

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
    write(
        &ui.brain,
        "inbox/20261215T090000Z-broken.md",
        "no frontmatter\n",
    );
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
            assert!(
                b.contains(&format!("<span class=\"op {op}\">{op}</span>")),
                "{op}"
            );
            assert!(b.contains(&format!("<code>{target}</code>")), "{target}");
            assert!(
                b.contains(&format!("<span class=\"c-by\">{by}</span>")),
                "{by}"
            );
        }
        // Titles: the proposal's own heading, else the note's.
        assert!(b.contains("<b>Cache lesson</b>") && b.contains("<b>Shop notes</b>"));
        // Oldest first, by id.
        let order: Vec<usize> = ["20261215T090000Z-broken", P1.0, P2.0, P3.0, P4.0]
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
    assert!(b.contains("<span class=\"c-score\">0.91</span><span class=\"c-mark\"><span class=\"tag strong\">strong</span>"), "{b}");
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

// ---------- review ----------

fn git_out(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn head(ui: &Ui) -> String {
    git_out(&ui.brain, &["rev-parse", "HEAD"])
        .trim()
        .to_string()
}

fn sha7(sha: &str) -> &str {
    &sha[..7]
}

fn read(ui: &Ui, rel: &str) -> String {
    fs::read_to_string(ui.brain.join(rel)).unwrap()
}

fn location(r: &Resp) -> String {
    assert_eq!(r.status, 303, "{}", r.body);
    r.headers["location"].clone()
}

#[test]
fn the_review_page_shows_the_proposal_and_the_diff_against_the_note() {
    let ui = start("", &[P1, P2]);
    let r = get(&ui, &format!("/review/{}", P1.0));
    assert_eq!(r.status, 200);
    let b = &r.body;
    assert_no_inline_code(b, "review");
    // What the proposal says about itself.
    assert!(b.contains("<code>projects/shop/notes.md</code>"), "{b}");
    assert!(b.contains("<h1>Shop notes</h1>"));
    assert!(b.contains("<span class=\"op update\">update</span>"));
    assert!(b.contains("<b>claude-code</b>") && b.contains("<b>session 1</b>"));
    assert!(b.contains("Orders now ship on Tuesday."));
    assert!(b.contains("1 of 2"));
    // The diff: the note's line numbers, the changed line removed and added, the words marked.
    assert!(
        b.contains("class=\"dl del\"") && b.contains("class=\"dl add\""),
        "{b}"
    );
    assert!(b.contains("<mark class=\"w\">Monday</mark>"), "{b}");
    assert!(b.contains("<mark class=\"w\">Tuesday</mark>"), "{b}");
    assert!(b.contains("<span class=\"m\">-</span>") && b.contains("<span class=\"m\">+</span>"));
    assert!(
        b.contains("<span class=\"g\">4</span><span class=\"g\"></span>"),
        "{b}"
    );
    assert!(
        b.contains("<span class=\"g\"></span><span class=\"g\">4</span>"),
        "{b}"
    );
    assert!(
        b.contains("<span class=\"plus\">+1</span>")
            && b.contains("<span class=\"minus\">-1</span>"),
        "{b}"
    );
    // Every decision is a button or a link that works without a script.
    for needle in [
        "name=\"decision\" value=\"approve\"",
        "name=\"decision\" value=\"reject\"",
        "name=\"decision\" value=\"skip\"",
        "?mode=edit",
        "?mode=merge",
    ] {
        assert!(b.contains(needle), "{needle}");
    }
    for key in ["a", "e", "m", "r", "s", "j"] {
        assert!(b.contains(&format!("data-key=\"{key}\"")), "{key}");
    }
    // The next proposal is preloaded.
    assert!(b.contains(&format!(
        "<link rel=\"prefetch\" href=\"/review/{}\">",
        P2.0
    )));
    assert!(b.contains("waiting for your signature") || b.contains("not signed"));
}

#[test]
fn an_add_shows_the_whole_text_as_added() {
    let ui = start("", &[P1, P2]);
    let b = get(&ui, &format!("/review/{}", P2.0)).body;
    assert!(b.contains("class=\"dl add\""), "{b}");
    assert!(!b.contains("class=\"dl del\""), "{b}");
    assert!(b.contains("Clear the cache after deploys."));
    assert!(b.contains("2 of 2"));
    assert!(b.contains(&format!("href=\"/review/{}\"", P1.0)));
    assert!(!b.contains("rel=\"prefetch\""));
}

#[test]
fn an_invalidate_says_what_it_does_instead_of_a_diff() {
    let ui = start("", &[P4]);
    let b = get(&ui, &format!("/review/{}", P4.0)).body;
    assert!(b.contains("marks the note invalidated"), "{b}");
    assert!(!b.contains("class=\"dl "));
}

#[test]
fn similar_notes_show_their_scores_and_open_beside_the_proposal() {
    let ui = start("", &[]);
    put_proposal(
        &ui.brain,
        &P1,
        "[{path: projects/shop/pinned.md, score: 0.91, protected: true}]",
    );
    let b = get(&ui, &format!("/review/{}", P1.0)).body;
    assert!(
        b.contains("<code>projects/shop/pinned.md</code><span class=\"score\">0.91</span> <span class=\"tag strong\">strong</span>"),
        "{b}"
    );
    assert!(b.contains("tag prot"));
    let side = get(
        &ui,
        &format!("/review/{}?with=projects/shop/pinned.md", P1.0),
    )
    .body;
    assert!(side.contains("id=\"side\""), "{side}");
    assert!(
        side.contains("Proposed text") && side.contains("Never ship on Sunday."),
        "{side}"
    );
    assert!(side.contains("Orders ship on Tuesday."));
    // A path that is not a note of this brain is not shown.
    let bad = get(&ui, &format!("/review/{}?with=../../etc/passwd", P1.0)).body;
    assert!(bad.contains("cannot be shown") && !bad.contains("root:"));
}

#[test]
fn a_note_changed_after_the_proposal_is_flagged_as_stale() {
    // Stale means a commit on the note newer than the time in the proposal's id; the file's own
    // timestamp does not count, so a checkout cannot raise a false warning.
    let ui = start("", &[]);
    let fresh = (
        "29990101T000000Z-fresh",
        "update",
        "projects/shop/notes.md",
        "x",
        "r",
        "# S\n",
    );
    let old = (
        "20000101T000000Z-old",
        "update",
        "projects/shop/notes.md",
        "x",
        "r",
        "# S\n",
    );
    put_proposal(&ui.brain, &fresh, "[]");
    put_proposal(&ui.brain, &old, "[]");
    // Proposed after the note's last commit: not stale, even though the file is touched now.
    write(
        &ui.brain,
        "projects/shop/notes.md",
        &read(&ui, "projects/shop/notes.md"),
    );
    assert!(!get(&ui, &format!("/review/{}", fresh.0))
        .body
        .contains("Stale"));
    // Proposed before the note's last commit: stale.
    let b = get(&ui, &format!("/review/{}", old.0)).body;
    assert!(
        b.contains("Stale: this note changed after the proposal"),
        "{b}"
    );
    // A new commit on the note makes the later proposal stale too.
    write(
        &ui.brain,
        "projects/shop/notes.md",
        "---\nstatus: active\n---\n# Shop notes\n\nChanged by hand.\n",
    );
    assert!(!get(&ui, &format!("/review/{}", fresh.0))
        .body
        .contains("Stale"));
    commit_all(&ui.brain, "hand edit");
    // The clock of this machine is before year 2999, so it stays fresh.
    assert!(!get(&ui, &format!("/review/{}", fresh.0))
        .body
        .contains("Stale"));
    // An add of a note that exists now, and an update of one that does not.
    put_proposal(
        &ui.brain,
        &(
            "20261215T150000Z-a",
            "add",
            "projects/shop/notes.md",
            "x",
            "r",
            "# A\n",
        ),
        "[]",
    );
    put_proposal(
        &ui.brain,
        &(
            "20261215T160000Z-b",
            "update",
            "projects/shop/none.md",
            "x",
            "r",
            "# B\n",
        ),
        "[]",
    );
    assert!(get(&ui, "/review/20261215T150000Z-a")
        .body
        .contains("exists already"));
    assert!(get(&ui, "/review/20261215T160000Z-b")
        .body
        .contains("does not exist"));
}

#[test]
fn approving_commits_through_the_same_code_as_the_cli_and_goes_to_the_next_one() {
    let ui = start("", &[P1, P2]);
    let before = head(&ui);
    let r = post(
        &ui,
        &format!("/review/{}", P1.0),
        &[("decision", "approve")],
    );
    assert_eq!(location(&r), format!("/review/{}?done=1", P2.0));
    let after = head(&ui);
    assert_ne!(before, after);
    assert_eq!(
        git_out(&ui.brain, &["log", "-1", "--format=%s"]).trim(),
        format!("fbrain: update projects/shop/notes.md ({})", P1.0)
    );
    assert!(read(&ui, "projects/shop/notes.md").contains("Orders ship on Tuesday."));
    assert!(!ui.brain.join(format!("inbox/{}.md", P1.0)).exists());
    // The witness line of the next page says what happened, in the CLI's words.
    let line = format!("approved {} ({})", P1.0, sha7(&after));
    let next = get(&ui, &location(&r));
    assert_eq!(next.status, 200);
    assert!(
        next.body
            .contains(&format!("<span class=\"line\">{line}</span>")),
        "{}",
        next.body
    );
    assert!(next.body.contains("1 of 1"));
    // The same words as `fbrain review --approve`.
    let cli = Sandbox::new();
    let b2 = make_brain(&cli, "", &[P1]);
    let out = cli
        .cmd()
        .arg("--brain")
        .arg(&b2)
        .args(["review", P1.0, "--approve", "--yes-i-am-faisal"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let out = String::from_utf8(out).unwrap();
    assert_eq!(
        out.trim().split(" (").next().unwrap(),
        line.split(" (").next().unwrap()
    );
    assert!(out.trim().ends_with(')') && out.starts_with("approved "));
}

#[test]
fn the_last_decision_returns_to_the_inbox_with_a_line_saying_what_happened() {
    let ui = start("", &[P2]);
    let r = post(
        &ui,
        &format!("/review/{}", P2.0),
        &[("decision", "approve")],
    );
    let to = location(&r);
    assert_eq!(to, "/?done=1");
    let page = get(&ui, &to).body;
    assert!(page.contains(&format!("approved {} (", P2.0)), "{page}");
    assert!(page.contains("Nothing is waiting"));
    assert!(read(&ui, "projects/shop/lessons/cache.md").contains("Clear the cache after deploys."));
}

#[test]
fn reject_says_rejected_and_commits_nothing() {
    let ui = start("", &[P1, P2]);
    let before = head(&ui);
    let r = post(&ui, &format!("/review/{}", P1.0), &[("decision", "reject")]);
    assert_eq!(head(&ui), before);
    assert!(!ui.brain.join(format!("inbox/{}.md", P1.0)).exists());
    assert!(read(&ui, "projects/shop/notes.md").contains("Orders ship on Monday."));
    let page = get(&ui, &location(&r)).body;
    assert!(
        page.contains(&format!("<span class=\"line\">rejected {}</span>", P1.0)),
        "{page}"
    );
}

#[test]
fn skip_changes_nothing_and_moves_on() {
    let ui = start("", &[P1, P2]);
    let before = head(&ui);
    let r = post(&ui, &format!("/review/{}", P1.0), &[("decision", "skip")]);
    assert!(location(&r).starts_with(&format!("/review/{}?done=", P2.0)));
    assert_eq!(head(&ui), before);
    assert!(ui.brain.join(format!("inbox/{}.md", P1.0)).exists());
    // Skipping the last one goes back to the inbox.
    let r = post(&ui, &format!("/review/{}", P2.0), &[("decision", "skip")]);
    assert!(location(&r).starts_with("/?done="));
}

#[test]
fn edit_then_approve_writes_the_edited_text() {
    let ui = start("", &[P1, P2]);
    let page = get(&ui, &format!("/review/{}?mode=edit", P2.0)).body;
    assert!(
        page.contains("<textarea id=\"body\" name=\"body\""),
        "{page}"
    );
    assert!(page.contains("Clear the cache after deploys."));
    let r = post(
        &ui,
        &format!("/review/{}", P2.0),
        &[
            ("decision", "edit"),
            (
                "body",
                "# Cache lesson\r\n\r\nClear the cache before deploys.\r\n",
            ),
        ],
    );
    assert_eq!(r.status, 303, "{}", r.body);
    let note = read(&ui, "projects/shop/lessons/cache.md");
    assert!(note.contains("Clear the cache before deploys."), "{note}");
    assert!(
        !note.contains("after deploys") && !note.contains('\r'),
        "{note}"
    );
    assert_eq!(
        git_out(&ui.brain, &["log", "-1", "--format=%s"]).trim(),
        format!("fbrain: add projects/shop/lessons/cache.md ({})", P2.0)
    );
}

#[test]
fn merge_into_picks_a_note_by_search_and_merges_there() {
    let ui = start("", &[P2]);
    // Without a note picked, nothing happens.
    assert_eq!(
        post(&ui, &format!("/review/{}", P2.0), &[("decision", "merge")]).status,
        400
    );
    let page = get(&ui, &format!("/review/{}?mode=merge&q=tea", P2.0)).body;
    assert!(
        page.contains("name=\"rel_path\" value=\"projects/shop/notes.md\""),
        "{page}"
    );
    assert!(page.contains("Merge into this note"));
    let r = post(
        &ui,
        &format!("/review/{}", P2.0),
        &[
            ("decision", "merge"),
            ("rel_path", "projects/shop/notes.md"),
        ],
    );
    assert_eq!(r.status, 303, "{}", r.body);
    let note = read(&ui, "projects/shop/notes.md");
    assert!(note.contains("Clear the cache after deploys."), "{note}");
    assert!(note.contains("The shop sells tea."));
    assert!(!ui.brain.join("projects/shop/lessons/cache.md").exists());
    let sha = head(&ui);
    let page = get(&ui, &location(&r)).body;
    assert!(
        page.contains(&format!(
            "merged {} into projects/shop/notes.md ({})",
            P2.0,
            sha7(&sha)
        )),
        "{page}"
    );
}

#[test]
fn a_protected_note_needs_its_name_typed_before_it_changes() {
    let ui = start("", &[]);
    let p: Prop = (
        "20261215T100000Z-pinned",
        "update",
        "projects/shop/pinned.md",
        "codex",
        "r",
        "# Pinned rules\n\nShip on Sunday.\n",
    );
    put_proposal(&ui.brain, &p, "[]");
    let path = format!("/review/{}", p.0);
    let before = head(&ui);
    let page = get(&ui, &path).body;
    assert!(page.contains("This note is protected"), "{page}");
    // Approve alone does not go through: the page asks for the path.
    let r = post(&ui, &path, &[("decision", "approve")]);
    assert_eq!(r.status, 200);
    assert!(
        r.body
            .contains("protected note <code>projects/shop/pinned.md</code>"),
        "{}",
        r.body
    );
    assert!(r.body.contains("name=\"confirm\"") && r.body.contains("Approve anyway"));
    assert_eq!(head(&ui), before);
    assert!(read(&ui, "projects/shop/pinned.md").contains("Never ship on Sunday."));
    // A wrong name is refused and says so.
    let r = post(
        &ui,
        &path,
        &[
            ("decision", "approve"),
            ("confirm", "projects/shop/other.md"),
        ],
    );
    assert_eq!(r.status, 200);
    assert!(
        r.body.contains("not the path of the protected note"),
        "{}",
        r.body
    );
    assert_eq!(head(&ui), before);
    // Edit and merge carry their text through the question.
    let r = post(
        &ui,
        &path,
        &[
            ("decision", "edit"),
            ("body", "# Pinned rules\n\nEdited.\n"),
        ],
    );
    assert!(
        r.body.contains("<textarea name=\"body\" hidden>") && r.body.contains("Edited."),
        "{}",
        r.body
    );
    // The right name goes through.
    let r = post(
        &ui,
        &path,
        &[
            ("decision", "edit"),
            ("body", "# Pinned rules\n\nEdited.\n"),
            ("confirm", "projects/shop/pinned.md"),
        ],
    );
    assert_eq!(r.status, 303, "{}", r.body);
    assert!(read(&ui, "projects/shop/pinned.md").contains("Edited."));
    assert_ne!(head(&ui), before);
}

#[test]
fn an_unreadable_file_can_be_rejected_and_nothing_else() {
    let ui = start("", &[P1]);
    write(
        &ui.brain,
        "inbox/20261215T090000Z-broken.md",
        "no frontmatter\n",
    );
    let page = get(&ui, "/review/20261215T090000Z-broken").body;
    assert!(
        page.contains("fbrain cannot read this file as a proposal"),
        "{page}"
    );
    assert!(page.contains("value=\"reject\"") && !page.contains("value=\"approve\""));
    let r = post(
        &ui,
        "/review/20261215T090000Z-broken",
        &[("decision", "approve")],
    );
    assert!(r.status >= 400);
    assert!(ui.brain.join("inbox/20261215T090000Z-broken.md").exists());
    let r = post(
        &ui,
        "/review/20261215T090000Z-broken",
        &[("decision", "reject")],
    );
    assert_eq!(r.status, 303);
    assert!(!ui.brain.join("inbox/20261215T090000Z-broken.md").exists());
}

#[test]
fn a_decision_that_fails_shows_why_and_keeps_the_proposal() {
    let ui = start("", &[]);
    // An add of a note that exists already is refused by the review code.
    let p: Prop = (
        "20261215T100000Z-dup",
        "add",
        "projects/shop/notes.md",
        "x",
        "r",
        "# New\n",
    );
    put_proposal(&ui.brain, &p, "[]");
    let r = post(&ui, &format!("/review/{}", p.0), &[("decision", "approve")]);
    assert_eq!(r.status, 422, "{}", r.body);
    assert!(
        r.body.contains("Not done: ") && r.body.contains("target exists"),
        "{}",
        r.body
    );
    assert!(ui.brain.join(format!("inbox/{}.md", p.0)).exists());
    // A proposal that is not in the inbox is not found.
    assert_eq!(
        post(&ui, "/review/nothing", &[("decision", "reject")]).status,
        404
    );
    assert_eq!(get(&ui, "/review/nothing").status, 404);
    assert_eq!(
        post(&ui, &format!("/review/{}", p.0), &[("decision", "bogus")]).status,
        400
    );
}

#[test]
fn a_write_to_a_review_route_needs_our_own_origin() {
    let ui = start("", &[P1]);
    let path = format!("/review/{}", P1.0);
    let before = head(&ui);
    for from in [
        None,
        Some(("Origin", "http://evil.example".to_string())),
        Some(("Origin", "null".to_string())),
        Some((
            "Origin",
            format!("http://127.0.0.1:{}", ui.port.wrapping_add(1)),
        )),
    ] {
        for decision in ["approve", "reject", "skip", "edit", "merge"] {
            let r = post_from(
                &ui,
                &path,
                &[
                    ("decision", decision),
                    ("body", "x"),
                    ("rel_path", "projects/shop/notes.md"),
                ],
                from.clone(),
            );
            assert_eq!(r.status, 403, "{decision} {from:?}");
        }
    }
    assert_eq!(head(&ui), before);
    assert!(ui.brain.join(format!("inbox/{}.md", P1.0)).exists());
    assert!(read(&ui, "projects/shop/notes.md").contains("Monday"));
    // Not a form.
    let r = raw(
        &ui,
        "POST",
        &path,
        &[
            host(&ui),
            origin(&ui),
            ("Content-Type", "text/plain".into()),
        ],
        b"decision=reject",
    );
    assert_eq!(r.status, 415);
    // Only GET, HEAD and POST.
    let r = raw(&ui, "DELETE", &path, &[host(&ui), origin(&ui)], b"");
    assert_eq!(r.status, 405);
}

#[test]
fn hostile_text_is_shown_as_text_on_every_review_page() {
    let hostile = "</textarea><script>alert(1)</script><b>boom</b>\"'";
    let ui = start("", &[]);
    let id = "20261215T100000Z-x";
    put_proposal(
        &ui.brain,
        &(
            id,
            "update",
            "projects/shop/notes.md",
            "<b>boom</b>\"><img/src=x/onerror=alert(1)>",
            "<script>alert(1)</script>",
            &format!("# {hostile}\n\n{hostile}\n<iframe src=x>\n"),
        ),
        "[{path: \"a\\\"><img/src=x/onerror=alert(1)>.md\", score: 0.9, protected: false}, {path: projects/shop/notes.md, score: 0.8, protected: false}]",
    );
    // A second proposal whose target path is hostile.
    put_proposal(
        &ui.brain,
        &(
            "20261215T110000Z-y",
            "add",
            "a\"><script>alert(1)</script>.md",
            "<b>boom</b>",
            "r",
            "body\n",
        ),
        "[]",
    );
    let q = pct(hostile);
    let w = pct("projects/shop/notes.md");
    for (path, what) in [
        (format!("/review/{id}"), "review"),
        (format!("/review/{id}?mode=edit"), "edit"),
        (format!("/review/{id}?mode=merge"), "merge"),
        (format!("/review/{id}?mode=merge&q={q}"), "merge search"),
        (format!("/review/{id}?with={w}"), "side by side"),
        (format!("/review/{id}?with={q}"), "side by side, bad path"),
        ("/review/20261215T110000Z-y".to_string(), "hostile target"),
        ("/".to_string(), "inbox"),
    ] {
        let r = get(&ui, &path);
        assert_eq!(r.status, 200, "{what}");
        assert_inert(&r.body, what);
    }
    let b = get(&ui, &format!("/review/{id}")).body;
    assert!(b.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{b}");
    // Errors and the protected question carry the same care.
    let r = post(
        &ui,
        &format!("/review/{id}"),
        &[("decision", "merge"), ("rel_path", hostile)],
    );
    assert_inert(&r.body, "failed merge");
    // An edit that is refused (the note exists) gives the owner's text back, escaped.
    let dup: Prop = (
        "20261215T120000Z-dup",
        "add",
        "projects/shop/notes.md",
        "x",
        "r",
        "# New\n",
    );
    put_proposal(&ui.brain, &dup, "[]");
    let r = post(
        &ui,
        &format!("/review/{}", dup.0),
        &[("decision", "edit"), ("body", hostile)],
    );
    assert_eq!(r.status, 422, "{}", r.body);
    assert_inert(&r.body, "failed edit");
    assert!(
        r.body.contains("&lt;/textarea&gt;&lt;script&gt;"),
        "{}",
        r.body
    );
}

#[test]
fn the_keyboard_script_is_one_external_file() {
    let ui = start("", &[P1]);
    let b = get(&ui, &format!("/review/{}", P1.0)).body;
    assert_eq!(b.matches("<script").count(), 1);
    assert!(b.contains("<script src=\"/assets/app.js\" defer></script>"));
    let js = get(&ui, "/assets/app.js").body;
    for key in ["data-key", "keydown", "\"?\""] {
        assert!(js.contains(key), "{key}");
    }
}

// ---------- the auto-approved digest ----------

/// At most one test holds the embedding model at a time: each starts a resident process that
/// loads it, and automatic approval needs the scores.
static MODEL: std::sync::Mutex<()> = std::sync::Mutex::new(());

const RULES: [&str; 8] = [
    "enabled",
    "safe-target",
    "op",
    "path",
    "size",
    "source",
    "similarity",
    "no-secrets",
];
const CATS: &str = "Two cats sleep on the warm roof tiles all afternoon.\n";
const MARATHON: &str = "The marathon route crosses the river twice near the old stone bridge.\n";

struct Auto {
    ui: Ui,
    _model: std::sync::MutexGuard<'static, ()>,
}

/// A brain with automatic approval on, the embedding model installed, and the UI running.
fn auto_ui(config: &str) -> Auto {
    let guard = MODEL.lock().unwrap_or_else(|e| e.into_inner());
    let sb = Sandbox::new();
    let b = sb.fixture_brain("semantic");
    fs::write(
        b.join(".fbrain.toml"),
        format!("name = \"semantic\"\n{config}"),
    )
    .unwrap();
    write(
        &b,
        "projects/shop/work-log/2026-12.md",
        "# Work log\n\n- Monday: the build was fixed.\n",
    );
    sb.cmd()
        .env(
            "FBRAIN_TEST_MODEL_DIR",
            std::env::var("FBRAIN_TEST_MODEL_DIR").expect("set FBRAIN_TEST_MODEL_DIR"),
        )
        .env_remove("FBRAIN_OFFLINE")
        .args(["doctor", "--fix"])
        .assert()
        .success();
    git(&b, &["init", "-q"]);
    commit_all(&b, "init");
    Auto {
        ui: start_with(sb, b),
        _model: guard,
    }
}

impl Auto {
    /// Proposes `body` for `target` as `by`; the commit is dated `date` when given. Returns the
    /// proposal id.
    fn propose(&self, target: &str, by: &str, body: &str, date: Option<&str>) -> String {
        let mut c = self.ui.sb.cmd();
        c.env(
            "FBRAIN_TEST_MODEL_DIR",
            std::env::var("FBRAIN_TEST_MODEL_DIR").unwrap(),
        )
        .env_remove("FBRAIN_OFFLINE");
        if let Some(d) = date {
            c.env("GIT_COMMITTER_DATE", d).env("GIT_AUTHOR_DATE", d);
        }
        c.arg("--brain")
            .arg(&self.ui.brain)
            .arg("propose")
            .args(["--rationale", "r", "--source", "s", "--by", by])
            .args(["--op", "add", "--target", target])
            .write_stdin(body.to_string())
            .assert()
            .success();
        let subject = git_out(&self.ui.brain, &["log", "-1", "--format=%s"]);
        subject
            .trim()
            .strip_suffix(')')
            .and_then(|s| s.rsplit_once(" ("))
            .map(|(_, id)| id.to_string())
            .unwrap_or_else(|| panic!("not auto-approved: {subject}"))
    }
}

#[test]
fn the_digest_lists_carbon_copies_by_day_with_why_they_qualified() {
    let a = auto_ui("[auto_approve]\nenabled = true\n");
    let then = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 2 * 86400;
    let old = a.propose(
        "projects/shop/work-log/old.md",
        "claude-code",
        MARATHON,
        Some(&format!("{then} +0000")),
    );
    let new = a.propose("projects/shop/work-log/today.md", "codex", CATS, None);
    let ui = &a.ui;
    let sha = |id: &str| {
        let out = git_out(
            &ui.brain,
            &["log", "--format=%H", &format!("--grep=({id})$")],
        );
        out.lines().next().unwrap().to_string()
    };
    let r = get(ui, "/auto");
    assert_eq!(r.status, 200);
    let b = &r.body;
    assert_no_inline_code(b, "/auto");
    for (id, target, by) in [
        (&new, "projects/shop/work-log/today.md", "codex"),
        (&old, "projects/shop/work-log/old.md", "claude-code"),
    ] {
        assert!(
            b.contains(&format!("<code>{target}</code>")),
            "{target}\n{b}"
        );
        assert!(b.contains(&format!("from <b>{by}</b>")), "{by}");
        assert!(
            b.contains(&format!("<code>{}</code>", sha7(&sha(id)))),
            "{id}"
        );
        assert!(b.contains(&format!("name=\"id\" value=\"{id}\"")), "{id}");
    }
    assert!(
        b.contains(&format!("Rules passed: {}", RULES.join(", "))),
        "{b}"
    );
    assert!(!b.contains("class=\"rule\""), "{b}");
    assert!(b.contains("no model check") && b.contains("carbon copy"));
    assert!(b.contains("<span class=\"op add\">add</span>"));
    assert!(
        b.contains("7 days left") && b.contains("5 days left"),
        "{b}"
    );
    // Two days, newest first, each with its own heading.
    assert_eq!(b.matches("<section class=\"day\"").count(), 2, "{b}");
    assert!(b.find("today.md").unwrap() < b.find("old.md").unwrap());
    assert!(b.contains("1 change"));
    // Never looked: both are new.
    assert_eq!(b.matches("tag new").count(), 2, "{b}");
}

#[test]
fn viewing_the_digest_is_a_look_and_the_inbox_line_follows_it() {
    let a = auto_ui("[auto_approve]\nenabled = true\n");
    a.propose("projects/shop/work-log/a.md", "codex", CATS, None);
    a.propose("projects/shop/work-log/b.md", "codex", MARATHON, None);
    let ui = &a.ui;
    let inbox = get(ui, "/").body;
    assert!(
        inbox.contains("<a href=\"/auto\">2 auto-approved since you last looked</a>"),
        "{inbox}"
    );
    // The inbox does not count as a look; the digest does.
    assert!(get(ui, "/")
        .body
        .contains("2 auto-approved since you last looked"));
    let first = get(ui, "/auto").body;
    assert_eq!(first.matches("tag new").count(), 2);
    assert!(first.contains("2 new since you last looked"));
    let second = get(ui, "/auto").body;
    assert_eq!(second.matches("tag new").count(), 0, "{second}");
    assert!(!second.contains("new since you last looked"), "{second}");
    assert!(get(ui, "/")
        .body
        .contains("<a href=\"/auto\">2 auto-approved, none new</a>"));
    // The rail counts what can still be undone.
    assert!(second.contains("<span class=\"n\">2</span>"), "{second}");
}

#[test]
fn undo_reverts_the_change_with_the_cli_s_code_and_shows_a_refusal_as_a_message() {
    let a = auto_ui("[auto_approve]\nenabled = true\n");
    let id = a.propose("projects/shop/work-log/a.md", "codex", CATS, None);
    let ui = &a.ui;
    let auto_commit = head(ui);
    assert!(read(ui, "projects/shop/work-log/a.md").contains("roof tiles"));
    // A write from another site is refused and changes nothing.
    for from in [None, Some(("Origin", "http://evil.example".to_string()))] {
        let r = post_from(ui, "/auto/undo", &[("id", &id)], from);
        assert_eq!(r.status, 403);
    }
    assert_eq!(head(ui), auto_commit);
    assert_eq!(post(ui, "/auto/undo", &[]).status, 400);
    assert_eq!(get(ui, "/auto/undo").status, 405);
    // The undo.
    let r = post(ui, "/auto/undo", &[("id", &id)]);
    let to = location(&r);
    assert_eq!(to, "/auto?done=1");
    let after = head(ui);
    assert_ne!(after, auto_commit);
    assert_eq!(
        git_out(&ui.brain, &["log", "-1", "--format=%s"]).trim(),
        format!("undo {id}")
    );
    assert!(!ui.brain.join("projects/shop/work-log/a.md").exists());
    assert!(ui.brain.join(format!("inbox/{id}.md")).exists());
    let page = get(ui, &to).body;
    assert!(
        page.contains(&format!("undone {id} ({})", sha7(&after))),
        "{page}"
    );
    assert!(
        page.contains("class=\"notice\"") && page.contains("Nothing to look at"),
        "{page}"
    );
    // It is a pending proposal again.
    assert!(get(ui, "/")
        .body
        .contains(&format!("href=\"/review/{id}\"")));
    // Undoing twice, and undoing what was never auto-approved, say why.
    let r = post(ui, "/auto/undo", &[("id", &id)]);
    let page = get(ui, &location(&r)).body;
    assert!(
        page.contains("class=\"notice bad\"") && page.contains("already undone"),
        "{page}"
    );
    let r = post(ui, "/auto/undo", &[("id", "nothing-here")]);
    let page = get(ui, &location(&r)).body;
    assert!(
        page.contains("Not undone: no auto-approved change for proposal nothing-here"),
        "{page}"
    );
    assert_eq!(head(ui), after);
}

#[test]
fn an_empty_digest_says_whether_automatic_approval_is_on() {
    let off = start("", &[]);
    let b = get(&off, "/auto").body;
    assert!(b.contains("Automatic approval is off"), "{b}");
    assert!(b.contains("<code>[auto_approve]</code>"));
    assert_no_inline_code(&b, "empty /auto");
    let on = start("[auto_approve]\nenabled = true\n", &[]);
    let b = get(&on, "/auto").body;
    assert!(b.contains("Nothing has been approved automatically"), "{b}");
    assert!(!b.contains("Automatic approval is off"));
}

#[test]
fn hostile_text_on_the_digest_is_shown_as_text() {
    let a = auto_ui("[auto_approve]\nenabled = true\n");
    a.propose(
        &format!("projects/shop/work-log/{HOSTILE_NAME}"),
        "<script>alert(1)</script><b>boom</b>",
        CATS,
        None,
    );
    let b = get(&a.ui, "/auto").body;
    assert!(b.contains(HOSTILE_NAME_ESCAPED), "{b}");
    assert!(b.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{b}");
    assert_inert(&b, "/auto");
    let r = post(
        &a.ui,
        "/auto/undo",
        &[("id", "<script>alert(1)</script><b>boom</b>")],
    );
    let page = get(&a.ui, &location(&r)).body;
    assert_inert(&page, "/auto after a refusal");
}

#[test]
fn without_git_there_is_no_stale_warning() {
    let sb = Sandbox::new();
    let b = sb.root.join("brain");
    write(&b, ".fbrain.toml", "name = \"nogit\"\n");
    write(&b, "n.md", "# N\n\nText.\n");
    put_proposal(
        &b,
        &(
            "20000101T000000Z-old",
            "update",
            "n.md",
            "x",
            "r",
            "# N\n\nNew.\n",
        ),
        "[]",
    );
    let ui = start_with(sb, b);
    let page = get(&ui, "/review/20000101T000000Z-old");
    assert_eq!(page.status, 200);
    assert!(!page.body.contains("Stale"), "{}", page.body);
    assert!(page.body.contains("class=\"dl add\""));
}

#[test]
fn the_tags_follow_the_title_and_a_strong_match_gets_a_chip_with_its_own_column() {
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
    // Title, then its tags, in the same cell; the path below.
    assert!(
        b.contains("<span class=\"c-what\"><span class=\"t\"><b>Pinned rules</b> <span class=\"tag private\">private</span> <span class=\"tag prot\">protected</span></span><code>projects/shop/pinned.md</code></span>"),
        "{b}"
    );
    // Similar, with the strong chip after it and nothing red but its border.
    assert!(
        b.contains("<span>Similar</span>") && !b.contains("<span>Match</span>"),
        "{b}"
    );
    assert!(!b.contains("class=\"hi\""));
    // A weak match has no chip.
    let weak = start("", &[P2]);
    put_proposal(
        &weak.brain,
        &("20261215T120000Z-w", "add", "a/w.md", "x", "r", "# W\n"),
        "[{path: projects/shop/notes.md, score: 0.55, protected: false}]",
    );
    assert!(!get(&weak, "/").body.contains("tag strong"));
}

#[test]
fn a_digest_card_has_a_bold_title_the_path_below_and_the_rules_in_one_line() {
    let a = auto_ui("[auto_approve]\nenabled = true\n");
    a.propose("projects/shop/work-log/a.md", "codex", CATS, None);
    let b = get(&a.ui, "/auto").body;
    assert!(b.contains("<b>a</b>"), "{b}");
    assert!(
        b.contains("<p class=\"c-path\"><code>projects/shop/work-log/a.md</code></p>"),
        "{b}"
    );
    assert!(
        b.contains("<p class=\"c-rules\">Rules passed: enabled, safe-target"),
        "{b}"
    );
    assert!(!b.contains("class=\"rule\""), "{b}");
    assert!(b.contains("1 new since you last looked"));
    // Nothing new, no line.
    assert!(!get(&a.ui, "/auto")
        .body
        .contains("new since you last looked"));
}

#[test]
fn an_update_that_drops_a_section_shows_it_removed_in_the_diff() {
    let sb = Sandbox::new();
    let p: Prop = (
        "20261215T110000Z-plan",
        "update",
        "projects/shop/plan.md",
        "claude-code",
        "Only the status changed.",
        "# Plan\n\n## Status\n\nLive.\n",
    );
    let b = make_brain(&sb, "", &[p]);
    write(
        &b,
        "projects/shop/plan.md",
        "# Plan\n\n## Stack\n\nRails.\n\n## Status\n\nBuilding.\n",
    );
    let ui = start_with(sb, b);
    let body = get(&ui, &format!("/review/{}", p.0)).body;
    assert!(body.contains("against the note as it is now"), "{body}");
    let line = body
        .lines()
        .find(|l| l.contains("## Stack"))
        .unwrap_or_else(|| panic!("no ## Stack line: {body}"));
    assert!(line.contains("class=\"dl del\""), "{line}");
}
