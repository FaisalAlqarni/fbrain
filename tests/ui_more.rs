//! The reading and looking-after screens of `fbrain ui`: notes, search, health, stats and
//! settings. Tested against the real binary over raw HTTP, on temporary brains of made-up notes.
mod common;
mod ui_support;

use common::{commit_all, Sandbox};
use ui_support::*;

const NOTES: &str = "projects/shop/notes.md";

fn note(fm: &str, body: &str) -> String {
    format!("---\n{fm}---\n{body}")
}

/// The brain the notes tests use: every status, a private note, links both ways, and a note with
/// three versions in its history.
fn notes_ui() -> Ui {
    let sb = Sandbox::new();
    let b = brain_with(
        &sb,
        "",
        &[
            (
                NOTES,
                &note(
                    "status: active\nsource: session 1\naliases: [Shop, Store]\n",
                    "# Shop notes\n\nThe shop sells tea.\n",
                ),
            ),
            (
                "projects/shop/old.md",
                &note(
                    "status: superseded\nvalid_to: 2026-01-01\nsuperseded_by: \"[[notes]]\"\n",
                    "# Old shop\n\nSold coffee.\n",
                ),
            ),
            (
                "projects/shop/bad.md",
                &note(
                    "status: invalidated\nvalid_to: 2026-02-01\n",
                    "# Bad idea\n\nNo.\n",
                ),
            ),
            (
                "projects/shop/expired.md",
                &note(
                    "status: active\nvalid_to: 2020-01-01\n",
                    "# Expired\n\nGone.\n",
                ),
            ),
            (
                "me/diary.md",
                &note("private: true\n", "# Zebrafish diary\n\nSecret.\n"),
            ),
            ("other.md", "# Other\n\nSee [[notes]] and [[Shop]].\n"),
        ],
    );
    write(
        &b,
        NOTES,
        &note(
            "status: active\nsource: session 1\naliases: [Shop, Store]\n",
            "# Shop notes\n\nThe shop sells tea and cake.\n\nSee [[other]], [the site](https://example.com/a?b=1&c=2) and [bad](javascript:alert(1)).\n\n- one\n- two\n\n```\nlet x = \"<b>\";\n```\n\n<script>alert(1)</script>\n",
        ),
    );
    commit_all(&b, "fbrain: update projects/shop/notes.md (v2)");
    write(
        &b,
        NOTES,
        &note(
            "status: active\nsource: session 1\naliases: [Shop, Store]\n",
            "# Shop notes\n\nThe shop sells tea and cake.\n\nSee [[other]], [the site](https://example.com/a?b=1&c=2) and [bad](javascript:alert(1)).\n\n- one\n- two\n- three\n\n```\nlet x = \"<b>\";\n```\n\n<script>alert(1)</script>\n",
        ),
    );
    commit_all(&b, "fbrain: update projects/shop/notes.md (v3)");
    write(
        &b,
        "other.md",
        "# Other

See [[notes]] and [[Shop]]. Edited.
",
    );
    commit_all(&b, "touch other");
    start_with(sb, b)
}

#[test]
fn the_notes_tree_groups_by_folder_and_marks_status_and_private() {
    let ui = notes_ui();
    let r = get(&ui, "/notes");
    assert_eq!(r.status, 200);
    let b = &r.body;
    assert_no_inline_code(b, "/notes");
    assert!(b.contains("<span class=\"folder\">projects/</span>"), "{b}");
    assert!(b.contains("<span class=\"folder\">shop/</span>"));
    assert!(b.contains("<span class=\"folder\">me/</span>"));
    assert!(
        b.contains("href=\"/notes/projects/shop/notes.md\"") && b.contains("<b>Shop notes</b>")
    );
    // Private notes are shown and marked.
    assert!(
        b.contains("Zebrafish diary") && b.contains("tag private"),
        "{b}"
    );
    assert!(b.contains("<span class=\"st superseded\">superseded</span>"));
    assert!(b.contains("<span class=\"st invalidated\">invalidated</span>"));
    assert!(b.contains("<span class=\"st expired\">expired</span>"));
    // The filter shows how many notes each status has.
    assert!(
        b.contains("href=\"/notes?status=superseded\">superseded <span class=\"n\">1</span>"),
        "{b}"
    );
    assert!(
        b.contains("href=\"/notes\" aria-current=\"true\">All <span class=\"n\">6</span>"),
        "{b}"
    );
    assert!(
        b.contains("href=\"/notes?status=active\">active <span class=\"n\">3</span>"),
        "{b}"
    );
}

#[test]
fn the_status_filter_keeps_only_that_status() {
    let ui = notes_ui();
    for (status, want, not) in [
        ("superseded", "Old shop", "Shop notes"),
        ("invalidated", "Bad idea", "Old shop"),
        ("expired", "Expired", "Shop notes"),
        ("active", "Shop notes", "Old shop"),
    ] {
        let b = get(&ui, &format!("/notes?status={status}")).body;
        assert!(b.contains(want), "{status}: {b}");
        assert!(!b.contains(&format!("<b>{not}</b>")), "{status}");
        assert!(b.contains("aria-current=\"true\""), "{status}");
    }
    // Nothing of a status: a plain line. An unknown status is no filter.
    assert!(get(&ui, "/notes?status=done")
        .body
        .contains("No notes match."));
    assert!(get(&ui, "/notes?status=nonsense")
        .body
        .contains("<b>Old shop</b>"));
}

#[test]
fn a_note_shows_its_frontmatter_its_text_and_its_links_both_ways() {
    let ui = notes_ui();
    let r = get(&ui, &format!("/notes/{NOTES}"));
    assert_eq!(r.status, 200);
    let b = &r.body;
    assert_no_inline_code(b, "note");
    assert!(b.contains("<h1>Shop notes</h1>") && b.contains("<code>projects/shop/notes.md</code>"));
    // Frontmatter as a table, as the file has it.
    assert!(
        b.contains("<th scope=\"row\">status</th><td>active</td>"),
        "{b}"
    );
    assert!(b.contains("<th scope=\"row\">source</th><td>session 1</td>"));
    assert!(b.contains("<th scope=\"row\">aliases</th><td>Shop, Store</td>"));
    // Rendered text: list, code block, the wiki link to a note of the brain.
    assert!(
        b.contains("<li>three</li>")
            && b.contains("<pre><code>let x = &quot;&lt;b&gt;&quot;;</code></pre>"),
        "{b}"
    );
    assert!(b.contains("<a href=\"/notes/other.md\">other</a>"), "{b}");
    assert!(b.contains("<a href=\"https://example.com/a?b=1&amp;c=2\" rel=\"noopener noreferrer nofollow\">the site</a>"));
    // Nothing from the text is markup: no script link, no raw html.
    assert!(
        !b.contains("javascript:") && !b.contains("<script>alert"),
        "{b}"
    );
    assert!(b.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    // Links to and from.
    assert!(
        b.contains("<h2 id=\"out-h\">Links to <span class=\"n\">1</span>"),
        "{b}"
    );
    let back = &b[b.find("id=\"back-h\"").unwrap()..];
    assert!(
        back.contains("href=\"/notes/other.md\"")
            && back.contains("href=\"/notes/projects/shop/old.md\""),
        "{back}"
    );
    // A private note is shown, marked.
    let p = get(&ui, "/notes/me/diary.md").body;
    assert!(p.contains("Secret.") && p.contains("tag private"), "{p}");
}

#[test]
fn history_lists_the_commits_and_each_version_opens_at_the_same_scale() {
    let ui = notes_ui();
    let log = git_out(&ui.brain, &["log", "--format=%H", "--", NOTES]);
    let shas: Vec<&str> = log.lines().collect();
    assert_eq!(shas.len(), 3);
    let page = get(&ui, &format!("/notes/{NOTES}")).body;
    assert!(page.contains("<h2 id=\"hist-h\">History</h2>"), "{page}");
    for sha in &shas {
        assert!(
            page.contains(&format!("<code>{}</code>", &sha[..7])),
            "{sha}"
        );
        assert!(page.contains(&format!("?v={sha}\">View</a>")));
    }
    assert!(page.contains("fbrain: update projects/shop/notes.md (v3)"));
    assert!(page.contains("<span class=\"tag\">latest</span>"));
    // The oldest version: its own text, in the same layout, with a way back and a diff.
    let oldest = shas[2];
    let v = get(&ui, &format!("/notes/{NOTES}?v={oldest}"));
    assert_eq!(v.status, 200);
    assert!(
        v.body.contains("The shop sells tea.</p>") && !v.body.contains("cake"),
        "{}",
        v.body
    );
    assert!(v.body.contains("<article class=\"md\"") && v.body.contains("<table class=\"fm\">"));
    assert!(
        v.body.contains(&format!("Version of "))
            && v.body.contains(&format!("<code>{}</code>", &oldest[..7]))
    );
    assert!(
        v.body
            .contains(&format!("?diff={oldest}\">Changes since</a>")),
        "{}",
        v.body
    );
    // The diff of that version against the current text reuses the review diff.
    let d = get(&ui, &format!("/notes/{NOTES}?diff={oldest}")).body;
    assert!(
        d.contains("class=\"dl add\"") && d.contains("class=\"dl del\""),
        "{d}"
    );
    assert!(
        d.contains("<mark class=\"w\">") && d.contains("cake"),
        "{d}"
    );
    assert!(d.contains("Changes from <code>"));
    assert_no_inline_code(&d, "diff");
    // Only commits of this note's own history are shown: a sha of another file, a short or odd id.
    let other = git_out(&ui.brain, &["log", "-1", "--format=%H", "--", "other.md"]);
    let other = other.trim();
    for bad in [
        other.to_string(),
        "abc".to_string(),
        "../x".to_string(),
        "HEAD".to_string(),
        format!("{oldest}x"),
    ] {
        let r = get(&ui, &format!("/notes/{NOTES}?v={bad}"));
        assert_eq!(r.status, 200);
        assert!(!r.body.contains("Version of "), "{bad}");
        let r = get(&ui, &format!("/notes/{NOTES}?diff={bad}"));
        assert!(!r.body.contains("Changes from "), "{bad}");
    }
}

#[test]
fn a_brain_outside_git_has_notes_without_history() {
    let sb = Sandbox::new();
    let b = sb.root.join("brain");
    write(&b, ".fbrain.toml", "name = \"nogit\"\n");
    write(&b, "a.md", "# A\n\ntext\n");
    let ui = start_with(sb, b);
    let page = get(&ui, "/notes/a.md");
    assert_eq!(page.status, 200);
    assert!(page.body.contains("History needs git"), "{}", page.body);
}

#[test]
fn paths_that_are_not_notes_of_the_brain_are_not_found() {
    let ui = notes_ui();
    write(
        &ui.brain,
        "inbox/20261215T100000Z-x.md",
        "---\nop: add\n---\nbody\n",
    );
    for p in [
        "/notes/nothing.md",
        "/notes/../.fbrain.toml",
        "/notes/%2e%2e/%2e%2e/etc/passwd",
        "/notes/inbox/20261215T100000Z-x.md",
        "/notes/.git/config",
        "/notes/projects/shop",
        "/notes/%FF",
        "/notes/",
    ] {
        let r = get(&ui, p);
        assert!(r.status == 404, "{p}: {}", r.status);
        assert!(
            !r.body.contains("root:")
                && !r.body.contains("[package]")
                && !r.body.contains("op: add"),
            "{p}"
        );
    }
    let r = raw(
        &ui,
        "POST",
        "/notes/other.md",
        &[host(&ui), origin(&ui)],
        b"x=1",
    );
    assert_eq!(r.status, 405);
}

#[test]
fn hostile_text_in_a_note_is_shown_as_text_on_every_notes_page() {
    let sb = Sandbox::new();
    let hostile = "<script>alert(1)</script><b>boom</b>\"'";
    let b = brain_with(
        &sb,
        "",
        &[(
            "a<img-src=x>.md",
            &format!(
                "---\ntitle: \"{h}\"\nstatus: active\nweird: \"{h}\"\n---\n# {h}\n\n{h}\n\n[x](javascript:alert(1)) [[{h}]]\n\n```\n{h}\n```\n",
                h = hostile.replace('"', "'")
            ),
        )],
    );
    let ui = start_with(sb, b);
    let sha = git_out(&ui.brain, &["log", "-1", "--format=%H"])
        .trim()
        .to_string();
    for p in [
        "/notes".to_string(),
        "/notes?status=active".to_string(),
        format!("/notes/{}", pct("a<img-src=x>.md").replace("%2F", "/")),
        format!("/notes/{}?v={sha}", pct("a<img-src=x>.md")),
        format!("/notes/{}?diff={sha}", pct("a<img-src=x>.md")),
    ] {
        let r = get(&ui, &p);
        assert_eq!(r.status, 200, "{p}");
        assert_inert(&r.body, &p);
        assert!(!r.body.contains("javascript:"), "{p}");
    }
    let page = get(&ui, &format!("/notes/{}", pct("a<img-src=x>.md"))).body;
    assert!(
        page.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{page}"
    );
}

#[test]
fn notes_need_no_write_route() {
    let ui = notes_ui();
    assert_eq!(get(&ui, "/notes").status, 200);
    let r = raw(&ui, "POST", "/notes", &[host(&ui), origin(&ui)], b"x=1");
    assert_eq!(r.status, 405);
}

// ---------- search ----------

/// A brain with notes worth searching: a private one, a superseded one and an expired one.
fn search_ui() -> Ui {
    let sb = Sandbox::new();
    let b = brain_with(
        &sb,
        "",
        &[
            (
                "projects/shop/tea.md",
                &note(
                    "status: active\n",
                    "# Tea shipping\n\nOrders of oolong tea ship on Tuesday from the warehouse.\n",
                ),
            ),
            (
                "projects/shop/coffee.md",
                &note(
                    "status: superseded\nvalid_to: 2026-01-01\n",
                    "# Coffee shipping\n\nOrders of arabica coffee ship on Monday.\n",
                ),
            ),
            (
                "me/diary.md",
                &note(
                    "private: true\n",
                    "# Diary\n\nThe zebrafish tank needs cleaning on Sunday.\n",
                ),
            ),
            (
                "projects/shop/old-tea.md",
                &note(
                    "status: active\nvalid_to: 2020-01-01\n",
                    "# Old tea rules\n\nOolong tea rules from 2019.\n",
                ),
            ),
        ],
    );
    start_with(sb, b)
}

#[test]
fn search_returns_hits_with_scores_and_marks_private_ones() {
    let ui = search_ui();
    let r = get(&ui, "/search?q=oolong+tea");
    assert_eq!(r.status, 200);
    let b = &r.body;
    assert_no_inline_code(b, "/search");
    assert!(
        b.contains("href=\"/notes/projects/shop/tea.md\"") && b.contains("<b>Tea shipping</b>"),
        "{b}"
    );
    assert!(
        b.contains("class=\"score\">") && b.contains("Orders of oolong tea"),
        "{b}"
    );
    // No model is installed here, so it says why the matches are keywords.
    assert!(b.contains("Meaning-based search is off"), "{b}");
    // The form keeps what was asked.
    assert!(b.contains("value=\"oolong tea\""));
    // A private note is found and marked.
    let p = get(&ui, "/search?q=zebrafish").body;
    assert!(p.contains("Diary") && p.contains("tag private"), "{p}");
    // No hits and no query say so.
    assert!(get(&ui, "/search?q=qqqqzzzz")
        .body
        .contains("No notes match."));
    assert!(get(&ui, "/search").body.contains("Type words from a note"));
    assert!(get(&ui, "/search?q=%20%20")
        .body
        .contains("Type words from a note"));
}

#[test]
fn search_has_the_clis_history_as_of_and_status_options() {
    let ui = search_ui();
    // Superseded and expired notes are left out unless history is asked for.
    let plain = get(&ui, "/search?q=shipping").body;
    assert!(
        plain.contains("Tea shipping") && !plain.contains("Coffee shipping"),
        "{plain}"
    );
    let hist = get(&ui, "/search?q=shipping&history=1").body;
    assert!(
        hist.contains("Coffee shipping")
            && hist.contains("<span class=\"st superseded\">superseded</span>"),
        "{hist}"
    );
    assert!(
        hist.contains("name=\"history\" value=\"1\" checked"),
        "{hist}"
    );
    let old = get(&ui, "/search?q=oolong&history=1").body;
    assert!(old.contains("Old tea rules"), "{old}");
    assert!(!get(&ui, "/search?q=oolong").body.contains("Old tea rules"));
    // As of a date before the note expired it is valid, and a bad date is refused.
    let asof = get(&ui, "/search?q=oolong&as_of=2019-06-01").body;
    assert!(asof.contains("Old tea rules"), "{asof}");
    assert!(get(&ui, "/search?q=oolong&as_of=yesterday")
        .body
        .contains("As of needs a date"));
    // One status.
    let only = get(&ui, "/search?q=shipping&history=1&status=superseded").body;
    assert!(
        only.contains("Coffee shipping") && !only.contains("Tea shipping"),
        "{only}"
    );
}

#[test]
fn search_escapes_what_was_typed_and_what_it_finds() {
    let hostile = "<script>alert(1)</script><b>boom</b>\"'";
    let sb = Sandbox::new();
    let b = brain_with(
        &sb,
        "",
        &[(
            "x<img-src=x>.md",
            &note(
                "status: active\n",
                "# <script>alert(1)</script> <b>boom</b>\n\nwordzebra <script>alert(1)</script> <iframe src=x>\n",
            ),
        )],
    );
    let ui = start_with(sb, b);
    let r = get(
        &ui,
        &format!("/search?q={}", pct(&format!("wordzebra {hostile}"))),
    );
    assert_eq!(r.status, 200);
    assert_inert(&r.body, "typed");
    let r = get(&ui, "/search?q=wordzebra");
    assert!(
        r.body.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{}",
        r.body
    );
    assert_inert(&r.body, "found");
    let r = get(
        &ui,
        &format!(
            "/search?q=wordzebra&as_of={}&status={}",
            pct(hostile),
            pct(hostile)
        ),
    );
    assert_inert(&r.body, "options");
}

// ---------- health ----------

/// A brain with findings: a retired note without `valid_to` (fixable), a link that does not
/// resolve (not fixable), and no INDEX.md (fixable).
fn health_ui() -> Ui {
    let sb = Sandbox::new();
    let b = brain_with(
        &sb,
        "",
        &[
            (
                "projects/shop/old.md",
                &note(
                    "status: superseded\n",
                    "# Old shop\n\nSold coffee. See [[new]].\n",
                ),
            ),
            (
                "projects/shop/new.md",
                &note(
                    "status: active\n",
                    "# New shop\n\nSells tea. See [[nowhere]].\n",
                ),
            ),
        ],
    );
    start_with(sb, b)
}

#[test]
fn health_shows_the_checks_the_findings_and_what_is_installed() {
    let ui = health_ui();
    let r = get(&ui, "/health");
    assert_eq!(r.status, 200);
    let b = &r.body;
    assert_no_inline_code(b, "/health");
    // doctor: brain ok, the model not downloaded in this sandbox, index age.
    assert!(b.contains("<th scope=\"row\">brain</th>"), "{b}");
    assert!(
        b.contains("<th scope=\"row\">model</th>") && b.contains("lvl fail"),
        "{b}"
    );
    assert!(b.contains("index: "), "{b}");
    // Nothing installed yet.
    assert!(b.contains("Nothing is installed."), "{b}");
    // lint: grouped by rule, with the fixable ones marked and a Fix button.
    assert!(
        b.contains("A retired note has no valid_to") && b.contains("A link does not resolve"),
        "{b}"
    );
    assert!(b.contains("INDEX.md is out of date"));
    assert!(
        b.contains("<code>projects/shop/new.md</code></a> [[nowhere]] does not resolve"),
        "{b}"
    );
    assert!(b.contains("<span class=\"tag\">fixable</span>"));
    assert!(
        b.contains("action=\"/health/fix\"") && b.contains(">Fix 2</button>"),
        "{b}"
    );
    // After an install the hooks are listed per harness.
    ui.sb
        .cmd()
        .args(["install", "claude-code"])
        .assert()
        .success();
    let b = get(&ui, "/health").body;
    assert!(
        b.contains("<th scope=\"row\">claude-code</th>") && b.contains("entries present"),
        "{b}"
    );
}

#[test]
fn the_fix_button_does_what_lint_fix_does_and_says_what_changed() {
    let ui = health_ui();
    // The same brain fixed by the CLI, for comparison.
    let sb2 = Sandbox::new();
    let b2 = brain_with(
        &sb2,
        "",
        &[
            (
                "projects/shop/old.md",
                &note(
                    "status: superseded\n",
                    "# Old shop\n\nSold coffee. See [[new]].\n",
                ),
            ),
            (
                "projects/shop/new.md",
                &note(
                    "status: active\n",
                    "# New shop\n\nSells tea. See [[nowhere]].\n",
                ),
            ),
        ],
    );
    sb2.cmd()
        .arg("--brain")
        .arg(&b2)
        .args(["lint", "--fix", "--yes-i-am-faisal"])
        .assert()
        .success();
    let r = post(&ui, "/health/fix", &[]);
    let to = location(&r);
    assert_eq!(to, "/health?done=1");
    let page = get(&ui, &to).body;
    assert!(
        page.contains("class=\"notice\"")
            && page.contains("Fixed L008 projects/shop/old.md (no valid_to)"),
        "{page}"
    );
    assert!(page.contains("L010 INDEX.md"), "{page}");
    let sha = git_out(&ui.brain, &["rev-parse", "HEAD"]);
    assert!(
        page.contains(&format!("Committed {}.", &sha.trim()[..7])),
        "{page}"
    );
    // The same commit subject and the same files as the CLI made.
    let subject = |d: &std::path::Path| git_out(d, &["log", "-1", "--format=%s"]);
    assert_eq!(subject(&ui.brain), subject(&b2));
    assert_eq!(subject(&ui.brain).trim(), "fbrain: lint --fix (L008, L010)");
    let files = |d: &std::path::Path| git_out(d, &["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(files(&ui.brain), files(&b2));
    assert!(read(&ui.brain, "projects/shop/old.md").contains("valid_to:"));
    assert_eq!(
        read(&ui.brain, "projects/shop/old.md").lines().count(),
        read(&b2, "projects/shop/old.md").lines().count()
    );
    // What is left is only what needs a person, and there is nothing more to fix.
    let b = get(&ui, "/health").body;
    assert!(
        b.contains("A link does not resolve") && !b.contains("action=\"/health/fix\""),
        "{b}"
    );
    let r = post(&ui, "/health/fix", &[]);
    let page = get(&ui, &location(&r)).body;
    assert!(page.contains("Nothing needed fixing."), "{page}");
}

#[test]
fn a_fix_that_cannot_run_says_why_and_changes_nothing() {
    let ui = health_ui();
    // An uncommitted edit to a note the fix would rewrite.
    write(
        &ui.brain,
        "projects/shop/old.md",
        "---\nstatus: superseded\n---\n# Old shop\n\nEdited by hand.\n",
    );
    let before = git_out(&ui.brain, &["rev-parse", "HEAD"]);
    let r = post(&ui, "/health/fix", &[]);
    let page = get(&ui, &location(&r)).body;
    assert!(
        page.contains("class=\"notice bad\"")
            && page.contains("Not fixed:")
            && page.contains("uncommitted"),
        "{page}"
    );
    assert_eq!(git_out(&ui.brain, &["rev-parse", "HEAD"]), before);
    assert!(read(&ui.brain, "projects/shop/old.md").contains("Edited by hand."));
}

#[test]
fn a_write_to_the_fix_route_needs_our_own_origin_and_only_a_post() {
    let ui = health_ui();
    let before = git_out(&ui.brain, &["rev-parse", "HEAD"]);
    for from in [
        None,
        Some(("Origin", "http://evil.example".to_string())),
        Some(("Origin", "null".to_string())),
    ] {
        assert_eq!(post_from(&ui, "/health/fix", &[], from).status, 403);
    }
    assert_eq!(get(&ui, "/health/fix").status, 405);
    assert_eq!(git_out(&ui.brain, &["rev-parse", "HEAD"]), before);
    assert!(!ui.brain.join("INDEX.md").exists());
}

#[test]
fn health_escapes_hostile_note_names_and_findings() {
    let sb = Sandbox::new();
    let b = brain_with(
        &sb,
        "",
        &[(
            "a<img-src=x>.md",
            &note("status: superseded\n", "# <script>alert(1)</script>\n\n[[<b>boom</b>\"'<script>alert(1)</script>]] <iframe src=x>\n"),
        )],
    );
    let ui = start_with(sb, b);
    let r = get(&ui, "/health");
    assert_eq!(r.status, 200);
    assert_inert(&r.body, "/health");
    assert!(r.body.contains("&lt;img-src=x&gt;.md"), "{}", r.body);
    let r = post(&ui, "/health/fix", &[]);
    assert_inert(&get(&ui, &location(&r)).body, "after the fix");
}
