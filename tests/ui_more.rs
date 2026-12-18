//! The reading and looking-after screens of `fbrain ui`: notes, search, health, stats and
//! settings. Tested against the real binary over raw HTTP, on temporary brains of made-up notes.
mod common;
mod ui_support;

use common::{commit_all, git, Sandbox};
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
        v.body.contains("Version of ")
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
            HOSTILE_NAME,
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
        format!("/notes/{}", pct(HOSTILE_NAME).replace("%2F", "/")),
        format!("/notes/{}?v={sha}", pct(HOSTILE_NAME)),
        format!("/notes/{}?diff={sha}", pct(HOSTILE_NAME)),
    ] {
        let r = get(&ui, &p);
        assert_eq!(r.status, 200, "{p}");
        assert_inert(&r.body, &p);
        assert!(!r.body.contains("javascript:"), "{p}");
    }
    let page = get(&ui, &format!("/notes/{}", pct(HOSTILE_NAME))).body;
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
            HOSTILE_NAME,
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
    // A warning about a note that does not exist names it without a link to it.
    assert!(
        b.contains("<li><code>projects/shop/BRIEF.md</code> project has notes but no BRIEF.md <span class=\"tag\">warning</span></li>"),
        "{b}"
    );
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
            HOSTILE_NAME,
            &note("status: superseded\n", "# <script>alert(1)</script>\n\n[[<b>boom</b>\"'<script>alert(1)</script>]] <iframe src=x>\n"),
        )],
    );
    let ui = start_with(sb, b);
    let r = get(&ui, "/health");
    assert_eq!(r.status, 200);
    assert_inert(&r.body, "/health");
    assert!(r.body.contains(HOSTILE_NAME_ESCAPED), "{}", r.body);
    let r = post(&ui, "/health/fix", &[]);
    assert_inert(&get(&ui, &location(&r)).body, "after the fix");
}

// ---------- stats ----------

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// `yyyymmddThhmmssZ` of a time, as a proposal id starts.
fn stamp(secs: i64) -> String {
    let z = secs.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let s = secs.rem_euclid(86400);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

fn date(secs: i64) -> String {
    let s = stamp(secs);
    format!("{}-{}-{}", &s[0..4], &s[4..6], &s[6..8])
}

/// A commit of everything changed, dated `at`.
fn commit_at(dir: &std::path::Path, msg: &str, at: i64) {
    git(dir, &["add", "-A"]);
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(["commit", "-q", "--allow-empty", "-m", msg])
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_AUTHOR_DATE", format!("@{at} +0000"))
        .env("GIT_COMMITTER_DATE", format!("@{at} +0000"))
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "commit.gpgsign")
        .env("GIT_CONFIG_VALUE_0", "false")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn proposal_file(_id: &str, op: &str, target: &str, by: &str) -> String {
    format!("---\nop: {op}\ntarget: {target}\nproposed_by: {by}\nsource: s\nrationale: r\nconflicts: []\nconflicts_protected: false\n---\nbody\n")
}

/// A brain with a known history. Times are relative to now, so the numbers hold on any day.
fn stats_ui(by_hostile: Option<&str>) -> (Ui, i64) {
    let t = now();
    let (d1, d2) = (t - 2 * 86400, t - 86400);
    let sb = Sandbox::new();
    let b = sb.root.join("brain");
    write(&b, ".fbrain.toml", "name = \"stats\"\n");
    let big = "word ".repeat(3000);
    write(
        &b,
        "projects/old.md",
        &note("status: superseded\n", "# Old\n\nx\n"),
    );
    write(
        &b,
        "projects/bad.md",
        &note("status: invalidated\n", "# Bad\n\nx\n"),
    );
    write(
        &b,
        "projects/expired.md",
        &note("status: active\nvalid_to: 2020-01-01\n", "# Expired\n\nx\n"),
    );
    write(
        &b,
        "projects/big.md",
        &note("status: active\n", &format!("# Big\n\n{big}\n")),
    );
    git(&b, &["init", "-q"]);
    commit_at(&b, "init", t - 10 * 86400);
    let proposer = |p: &str| by_hostile.unwrap_or(p).to_string();
    // add by claude-code, then an update by codex, two days ago; waits of 1 h and 2 h.
    let id1 = format!("{}-a", stamp(d1 - 3600));
    write(
        &b,
        "projects/a.md",
        &note(
            &format!("status: active\nproposed_by: {}\n", proposer("claude-code")),
            "# A\n\nfirst\n",
        ),
    );
    commit_at(&b, &format!("fbrain: add projects/a.md ({id1})"), d1);
    let id2 = format!("{}-a2", stamp(d1 - 7200));
    write(
        &b,
        "projects/a.md",
        &note("status: active\nproposed_by: codex\n", "# A\n\nsecond\n"),
    );
    commit_at(&b, &format!("fbrain: update projects/a.md ({id2})"), d1);
    // An auto-approval by codex yesterday (30 min), and a merge by claude-code (4 h).
    let id3 = format!("{}-b", stamp(d2 - 1800));
    write(
        &b,
        &format!("inbox/{id3}.md"),
        &proposal_file(&id3, "add", "projects/b.md", "codex"),
    );
    commit_at(&b, &format!("fbrain: propose {id3}"), d2 - 60);
    std::fs::remove_file(b.join(format!("inbox/{id3}.md"))).unwrap();
    write(
        &b,
        "projects/b.md",
        &note("status: active\nproposed_by: codex\n", "# B\n\nauto\n"),
    );
    commit_at(&b, &format!("fbrain: add projects/b.md ({id3})\n\nfbrain-auto: rules=enabled,path; model=none\nfbrain-proposer: codex"), d2);
    let id4 = format!("{}-m", stamp(d2 - 14400));
    write(
        &b,
        "projects/a.md",
        &note(
            &format!("status: active\nproposed_by: {}\n", proposer("claude-code")),
            "# A\n\nsecond\nmerged\n",
        ),
    );
    commit_at(&b, &format!("fbrain: merge projects/a.md ({id4})"), d2);
    // A rejection of a committed proposal by opencode (10 min).
    let id5 = format!("{}-c", stamp(d2 - 600));
    write(
        &b,
        &format!("inbox/{id5}.md"),
        &proposal_file(&id5, "add", "projects/c.md", "opencode"),
    );
    commit_at(&b, &format!("fbrain: propose {id5}"), d2 - 700);
    std::fs::remove_file(b.join(format!("inbox/{id5}.md"))).unwrap();
    commit_at(&b, &format!("fbrain: reject projects/c.md ({id5})"), d2);
    // An auto-approval that was undone: not a decision any more.
    let id6 = format!("{}-u", stamp(d2 - 900));
    write(
        &b,
        &format!("inbox/{id6}.md"),
        &proposal_file(&id6, "add", "projects/u.md", "codex"),
    );
    commit_at(&b, &format!("fbrain: propose {id6}"), d2 - 800);
    std::fs::remove_file(b.join(format!("inbox/{id6}.md"))).unwrap();
    write(
        &b,
        "projects/u.md",
        &note("status: active\nproposed_by: codex\n", "# U\n\nx\n"),
    );
    commit_at(&b, &format!("fbrain: add projects/u.md ({id6})\n\nfbrain-auto: rules=x; model=none\nfbrain-proposer: codex"), d2 + 10);
    std::fs::remove_file(b.join("projects/u.md")).unwrap();
    write(
        &b,
        &format!("inbox/{id6}.md"),
        &proposal_file(&id6, "add", "projects/u.md", "codex"),
    );
    commit_at(&b, &format!("undo {id6}\n\nfbrain-undo: abc"), d2 + 20);
    std::fs::remove_file(b.join(format!("inbox/{id6}.md"))).unwrap();
    // Two proposals waiting now, not in git.
    let w1 = format!("{}-w1", stamp(t - 3 * 3600));
    let w2 = format!("{}-w2", stamp(t - 3600));
    write(
        &b,
        &format!("inbox/{w1}.md"),
        &proposal_file(&w1, "add", "projects/w1.md", &proposer("codex")),
    );
    write(
        &b,
        &format!("inbox/{w2}.md"),
        &proposal_file(&w2, "update", "projects/a.md", &proposer("claude-code")),
    );
    (start_with(sb, b), t)
}

#[test]
fn stats_counts_decisions_proposers_waits_and_notes_from_a_known_history() {
    let (ui, t) = stats_ui(None);
    let r = get(&ui, "/stats");
    assert_eq!(r.status, 200);
    let b = &r.body;
    assert_no_inline_code(b, "/stats");
    // Decisions: 3 by you (add, update, merge), 1 auto, 1 rejected; the undone auto is not counted.
    assert!(
        b.contains("<th scope=\"row\">Approved by you</th><td>3</td><td>60%</td>"),
        "{b}"
    );
    assert!(
        b.contains("<th scope=\"row\">Approved automatically</th><td>1</td><td>20%</td>"),
        "{b}"
    );
    assert!(
        b.contains("<th scope=\"row\">Rejected</th><td>1</td><td>20%</td>"),
        "{b}"
    );
    assert!(
        b.contains("<th scope=\"row\">Auto-approvals undone</th><td>1</td>"),
        "{b}"
    );
    assert!(b.contains("Shares are of the 5 decisions"), "{b}");
    // The chart: a bar per kind and day, drawn on the server, no script.
    assert!(
        b.contains("<svg class=\"chart\"") && b.contains("role=\"img\""),
        "{b}"
    );
    let (d1, d2) = (date(t - 2 * 86400), date(t - 86400));
    for (day, kind) in [(&d1, "add"), (&d1, "update"), (&d2, "add"), (&d2, "merge")] {
        assert!(
            b.contains(&format!("<title>{day} {kind}: 1</title>")),
            "{day} {kind}: {b}"
        );
    }
    assert!(
        b.contains("<li><span class=\"sw add\" aria-hidden=\"true\"></span>add <b>2</b></li>"),
        "{b}"
    );
    assert!(
        b.contains("<li><span class=\"sw merge\"") || b.contains("merge <b>1</b>"),
        "{b}"
    );
    // By proposer, decided and waiting together.
    assert!(
        b.contains("claude-code <span class=\"sub\">2 decided, 1 waiting</span>"),
        "{b}"
    );
    assert!(
        b.contains("codex <span class=\"sub\">2 decided, 1 waiting</span>"),
        "{b}"
    );
    assert!(
        b.contains("opencode <span class=\"sub\">1 decided, 0 waiting</span>"),
        "{b}"
    );
    // Waiting: two now (oldest 3 h), median wait before a decision 1 h, longest 4 h.
    assert!(
        b.contains("<th scope=\"row\">Waiting now</th><td>2 (median age 3 h)</td>"),
        "{b}"
    );
    assert!(
        b.contains("<th scope=\"row\">Oldest waiting</th><td>3 h</td>"),
        "{b}"
    );
    assert!(
        b.contains("<th scope=\"row\">Median wait before a decision</th><td>1 h</td>"),
        "{b}"
    );
    assert!(
        b.contains("<th scope=\"row\">Longest wait before a decision</th><td>4 h</td>"),
        "{b}"
    );
    // Notes by status, the largest and the stalest.
    assert!(
        b.contains("<h2 id=\"notes-h\">Notes <span class=\"n\">6</span>"),
        "{b}"
    );
    assert!(
        b.contains("href=\"/notes?status=superseded\">superseded</a></th>")
            && b.contains("href=\"/notes?status=expired\">expired</a>"),
        "{b}"
    );
    let largest = &b[b.find("<h3>Largest</h3>").unwrap()..b.find("<h3>Stalest</h3>").unwrap()];
    assert!(
        largest.find("projects/big.md").unwrap()
            < largest.find("projects/a.md").unwrap_or(usize::MAX),
        "{largest}"
    );
    let stalest = &b[b.find("<h3>Stalest</h3>").unwrap()..];
    let first = stalest.find("projects/bad.md").unwrap();
    assert!(
        first < stalest.find("projects/expired.md").unwrap() && stalest.contains("10 d ago"),
        "{stalest}"
    );
}

#[test]
fn stats_of_a_brain_outside_git_still_shows_the_inbox_and_the_notes() {
    let sb = Sandbox::new();
    let b = sb.root.join("brain");
    write(&b, ".fbrain.toml", "name = \"nogit\"\n");
    write(&b, "a.md", "# A\n\nx\n");
    write(
        &b,
        "inbox/20261215T100000Z-x.md",
        &proposal_file("20261215T100000Z-x", "add", "n.md", "codex"),
    );
    let ui = start_with(sb, b);
    let r = get(&ui, "/stats");
    assert_eq!(r.status, 200);
    assert!(r.body.contains("not in git"), "{}", r.body);
    assert!(
        r.body
            .contains("<th scope=\"row\">Waiting now</th><td>1 (median age"),
        "{}",
        r.body
    );
    assert!(r.body.contains("Shares are of the 0 decisions"));
}

#[test]
fn stats_escapes_hostile_proposers() {
    let hostile = "<script>alert(1)</script><b>boom</b>";
    let (ui, _) = stats_ui(Some(hostile));
    let r = get(&ui, "/stats");
    assert_eq!(r.status, 200);
    assert!(
        r.body.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{}",
        r.body
    );
    assert_inert(&r.body, "/stats");
}

#[test]
fn stats_has_no_write_route() {
    let (ui, _) = stats_ui(None);
    assert_eq!(
        raw(&ui, "POST", "/stats", &[host(&ui), origin(&ui)], b"x=1").status,
        405
    );
}

// ---------- settings ----------

const SECRET: &str = "sk-SECRET123";

fn user_config(brain: &std::path::Path) -> String {
    format!(
        "# my config comment\ndefault = \"uimore\"\nserve_idle_minutes = 20\n\n[[brain]]\nname = \"uimore\"\npath = '{}'\n\n[llm]\napi_key = \"{SECRET}\"\nprovider = \"openai\"\nmodel = \"m1\"\nbase_url = \"https://user:pw@api.example.com/v1?token=abc\"\n\n[other]\nkeep = \"me\" # an unknown table\n",
        brain.display()
    )
}

const BRAIN_EXTRA: &str = "# a brain comment\ncustom = \"kept\"\n\n[auto_approve]\nenabled = true # why\nundo_days = 5\n\n[projects.shop]\nrepos = [\"/tmp/x\"]\n";

fn settings_ui() -> Ui {
    let sb = Sandbox::new();
    let b = brain_with(&sb, BRAIN_EXTRA, &[("a.md", "# A\n\nx\n")]);
    write(&sb.root.join("config"), "config.toml", &user_config(&b));
    start_with(sb, b)
}

fn user_file(ui: &Ui) -> std::path::PathBuf {
    ui.sb.root.join("config/config.toml")
}

/// What the page would post for the files as they are.
fn same_form(ui: &Ui) -> Vec<(String, String)> {
    let p = |k: &str, v: &str| (k.to_string(), v.to_string());
    vec![
        p("serve_idle", "20"),
        p("default", "uimore"),
        p("brain_a_0", "uimore"),
        p("brain_b_0", &ui.brain.display().to_string()),
        p("aa_present", "1"),
        p("aa_enabled", "1"),
        p("aa_ops", "add"),
        p("aa_ops", "update"),
        p("aa_paths", "projects/*/work-log/**\nprojects/*/lessons/**"),
        p("aa_max_conflict_score", "0.75"),
        p("aa_max_bytes", "8000"),
        p("aa_undo_days", "5"),
        p("aa_model_check", "off"),
        p("proj_a_0", "shop"),
        p("proj_b_0", "/tmp/x"),
    ]
}

fn with(form: &[(String, String)], changes: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = form
        .iter()
        .filter(|(k, _)| !changes.iter().any(|(c, _)| c == k))
        .cloned()
        .collect();
    out.extend(changes.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    out
}

fn send(ui: &Ui, path: &str, form: &[(String, String)]) -> Resp {
    let pairs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    post(ui, path, &pairs)
}

fn no_secret(r: &Resp, what: &str) {
    assert!(
        !r.body.contains(SECRET) && !r.body.contains("pw@") && !r.body.contains("token=abc"),
        "{what}: the key or the url's secrets are in the page"
    );
}

#[test]
fn settings_shows_every_key_with_help_and_never_the_api_key() {
    let ui = settings_ui();
    let r = get(&ui, "/settings");
    assert_eq!(r.status, 200);
    let b = &r.body;
    no_secret(&r, "/settings");
    assert_no_inline_code(b, "/settings");
    // Brains, maps, idle time.
    assert!(
        b.contains("name=\"brain_a_0\" value=\"uimore\"")
            && b.contains("name=\"serve_idle\"")
            && b.contains("value=\"20\""),
        "{b}"
    );
    assert!(b.contains("name=\"default\" type=\"text\" value=\"uimore\""));
    // Every [auto_approve] key, with its current value and a line of help.
    for needle in [
        "name=\"aa_enabled\" value=\"1\" checked",
        "name=\"aa_ops\" value=\"add\" checked",
        "name=\"aa_ops\" value=\"update\" checked",
        "projects/*/work-log/**\nprojects/*/lessons/**</textarea>",
        "name=\"aa_max_conflict_score\" type=\"text\" inputmode=\"decimal\" size=\"6\" value=\"0.75\"",
        "value=\"8000\"",
        "name=\"aa_undo_days\" type=\"text\" inputmode=\"numeric\" size=\"4\" value=\"5\"",
        "<option value=\"off\" selected>",
        "name=\"aa_allow_remote\" value=\"1\">",
        "Off by default. When on",
        "Days an automatic change can be undone",
        "Lets the model check use",
    ] {
        assert!(b.contains(needle), "{needle}\n{b}");
    }
    // The project repo map.
    assert!(
        b.contains("name=\"proj_a_0\" value=\"shop\"") && b.contains(">/tmp/x</textarea>"),
        "{b}"
    );
    // [llm]: endpoint without its userinfo or query, the key only as set or not set.
    assert!(
        b.contains("<th scope=\"row\">Endpoint</th><td>https://api.example.com</td>"),
        "{b}"
    );
    assert!(
        b.contains("<th scope=\"row\">API key</th><td>set</td>"),
        "{b}"
    );
    assert!(b.contains("<th scope=\"row\">Model</th><td>m1</td>"));
    // The theme is still here, and posts where it did.
    assert!(
        b.contains("action=\"/settings/theme\"") && b.contains("name=\"theme\" value=\"dark\"")
    );
}

#[test]
fn a_form_that_matches_the_files_has_nothing_to_change() {
    let ui = settings_ui();
    let before = (
        std::fs::read(user_file(&ui)).unwrap(),
        std::fs::read(ui.brain.join(".fbrain.toml")).unwrap(),
    );
    let r = send(&ui, "/settings/preview", &same_form(&ui));
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Nothing to change"), "{}", r.body);
    no_secret(&r, "no change");
    assert_eq!(
        before,
        (
            std::fs::read(user_file(&ui)).unwrap(),
            std::fs::read(ui.brain.join(".fbrain.toml")).unwrap()
        )
    );
}

#[test]
fn a_save_shows_the_diff_first_then_writes_keeping_comments_and_unknown_keys() {
    let ui = settings_ui();
    let user_before = std::fs::read_to_string(user_file(&ui)).unwrap();
    let brain_before = read(&ui.brain, ".fbrain.toml");
    let changed = with(
        &same_form(&ui),
        &[
            ("serve_idle", "25"),
            ("brain_a_1", "second"),
            ("brain_b_1", "/tmp/second-brain"),
            ("aa_undo_days", "9"),
            (
                "aa_paths",
                "projects/*/work-log/**\nprojects/*/lessons/**\nprojects/*/tips/**",
            ),
            ("aa_allow_remote", "1"),
            ("proj_a_1", "blog"),
            ("proj_b_1", "/tmp/blog\n/tmp/blog2"),
        ],
    );
    // Step one: the diff. Nothing is written.
    let p = send(&ui, "/settings/preview", &changed);
    assert_eq!(p.status, 200, "{}", p.body);
    no_secret(&p, "preview");
    assert_no_inline_code(&p.body, "preview");
    let plain = p
        .body
        .replace("<mark class=\"w\">", "")
        .replace("</mark>", "");
    let b = &plain;
    assert!(
        b.contains("Review the changes") && b.contains("Write these changes"),
        "{b}"
    );
    assert!(b.contains("serve_idle_minutes = 25"), "{b}");
    assert!(
        b.contains("/tmp/second-brain")
            && b.contains("undo_days = 9")
            && b.contains("projects/*/tips/**"),
        "{b}"
    );
    assert!(
        b.contains("allow_remote = true") && b.contains("/tmp/blog2"),
        "{b}"
    );
    // Where the key sits next to a change, it is hidden in the diff.
    assert!(b.contains("api_key = &quot;(hidden)&quot;"), "{b}");
    assert!(
        b.contains("action=\"/settings/save\"")
            && b.contains("name=\"old_user\"")
            && b.contains("name=\"old_brain\""),
        "{b}"
    );
    assert_eq!(
        std::fs::read_to_string(user_file(&ui)).unwrap(),
        user_before
    );
    assert_eq!(read(&ui.brain, ".fbrain.toml"), brain_before);
    // Step two: the confirming post carries the same fields and the hashes of the old files.
    let hashes: Vec<(String, String)> = ["old_user", "old_brain"]
        .iter()
        .map(|k| {
            let at = b.find(&format!("name=\"{k}\" value=\"")).unwrap()
                + format!("name=\"{k}\" value=\"").len();
            (k.to_string(), b[at..at + 64].to_string())
        })
        .collect();
    let mut confirm = changed.clone();
    confirm.extend(hashes);
    let s = send(&ui, "/settings/save", &confirm);
    assert_eq!(location(&s), "/settings?done=1");
    let page = get(&ui, "/settings?done=1");
    no_secret(&page, "after save");
    assert!(
        page.body.contains("class=\"notice\"") && page.body.contains("Saved "),
        "{}",
        page.body
    );
    let user = std::fs::read_to_string(user_file(&ui)).unwrap();
    let brain = read(&ui.brain, ".fbrain.toml");
    // What changed.
    assert!(
        user.contains("serve_idle_minutes = 25") && user.contains("/tmp/second-brain"),
        "{user}"
    );
    assert!(
        brain.contains("undo_days = 9")
            && brain.contains("projects/*/tips/**")
            && brain.contains("allow_remote = true"),
        "{brain}"
    );
    assert!(brain.contains("/tmp/blog2"), "{brain}");
    // What did not: comments, unknown keys and tables, the key itself, the first brain.
    for kept in [
        "# my config comment",
        &format!("api_key = \"{SECRET}\""),
        "[other]",
        "keep = \"me\" # an unknown table",
        "provider = \"openai\"",
    ] {
        assert!(user.contains(kept), "{kept}\n{user}");
    }
    for kept in [
        "# a brain comment",
        "custom = \"kept\"",
        "enabled = true # why",
        "repos = [\"/tmp/x\"]",
    ] {
        assert!(brain.contains(kept), "{kept}\n{brain}");
    }
    // Both files still load, and the running page sees the new value (the undo window of the digest).
    assert!(get(&ui, "/auto").body.contains("undo each one for 9 days"));
    assert!(get(&ui, "/settings")
        .body
        .contains("name=\"brain_a_1\" value=\"second\""));
    // The files are written, not committed.
    assert!(git_out(&ui.brain, &["status", "--porcelain"]).contains(".fbrain.toml"));
}

#[test]
fn a_save_without_a_matching_preview_is_refused() {
    let ui = settings_ui();
    let changed = with(&same_form(&ui), &[("aa_undo_days", "9")]);
    let before = read(&ui.brain, ".fbrain.toml");
    // No hashes at all, and the hash of something else.
    for extra in [vec![], vec![("old_brain".to_string(), "0".repeat(64))]] {
        let mut f = changed.clone();
        f.extend(extra);
        let r = send(&ui, "/settings/save", &f);
        assert_eq!(r.status, 409, "{}", r.body);
        assert!(r.body.contains("changed after the preview"), "{}", r.body);
        no_secret(&r, "refused save");
    }
    assert_eq!(read(&ui.brain, ".fbrain.toml"), before);
}

#[test]
fn a_file_changed_between_preview_and_save_is_not_overwritten() {
    let ui = settings_ui();
    let changed = with(&same_form(&ui), &[("aa_undo_days", "9")]);
    let p = send(&ui, "/settings/preview", &changed).body;
    let k = "name=\"old_brain\" value=\"";
    let at = p.find(k).unwrap() + k.len();
    let mut confirm = changed.clone();
    confirm.push(("old_brain".into(), p[at..at + 64].into()));
    confirm.push(("old_user".into(), String::new()));
    // Someone edits the brain file by hand.
    let edited = format!("{}# hand edit\n", read(&ui.brain, ".fbrain.toml"));
    write(&ui.brain, ".fbrain.toml", &edited);
    let r = send(&ui, "/settings/save", &confirm);
    assert_eq!(r.status, 409);
    assert_eq!(read(&ui.brain, ".fbrain.toml"), edited);
}

#[test]
fn an_invalid_form_is_refused_with_the_message_and_writes_nothing() {
    let ui = settings_ui();
    let before = (
        std::fs::read(user_file(&ui)).unwrap(),
        std::fs::read(ui.brain.join(".fbrain.toml")).unwrap(),
    );
    for (changes, message) in [
        (
            vec![("aa_undo_days", "0")],
            "undo_days must be between 1 and 365",
        ),
        (
            vec![("aa_undo_days", "x")],
            "Undo days must be a whole number",
        ),
        (
            vec![("aa_max_conflict_score", "2")],
            "max_conflict_score must be between 0 and 1",
        ),
        (
            vec![("aa_max_conflict_score", "high")],
            "conflict score must be a number",
        ),
        (vec![("aa_max_bytes", "0")], "max_bytes must be at least 1"),
        (vec![("aa_paths", "../etc/*")], "is not a note path pattern"),
        (vec![("aa_paths", "")], "paths must not be empty"),
        (vec![("aa_model_check", "always")], "model_check"),
        (
            vec![("serve_idle", "abc")],
            "Idle minutes must be a whole number",
        ),
        (
            vec![("serve_idle", "0")],
            "Idle minutes must be a whole number",
        ),
        (vec![("default", "nope")], "is not in the list of brains"),
        (
            vec![("brain_a_1", "uimore"), ("brain_b_1", "/x")],
            "used twice",
        ),
        (vec![("brain_a_1", "lonely")], "needs a name and a path"),
        (
            vec![("map_a_0", "/repos/x"), ("map_b_0", "ghost")],
            "names a brain",
        ),
    ] {
        for route in ["/settings/preview", "/settings/save"] {
            let r = send(&ui, route, &with(&same_form(&ui), &changes));
            assert_eq!(r.status, 422, "{changes:?} {route}: {}", r.body);
            assert!(
                r.body.contains("Nothing was written") && r.body.contains(message),
                "{changes:?}: {message}\n{}",
                r.body
            );
            no_secret(&r, "invalid");
        }
    }
    // Both ops unchecked is the config's own refusal.
    let none = same_form(&ui)
        .into_iter()
        .filter(|(k, _)| k != "aa_ops")
        .collect::<Vec<_>>();
    let r = send(&ui, "/settings/preview", &none);
    assert!(r.body.contains("ops must not be empty"), "{}", r.body);
    // What the owner typed is still in the form.
    let r = send(
        &ui,
        "/settings/preview",
        &with(
            &same_form(&ui),
            &[("aa_undo_days", "0"), ("brain_a_1", "kept-typing")],
        ),
    );
    assert!(
        r.body.contains("name=\"brain_a_1\" value=\"kept-typing\""),
        "{}",
        r.body
    );
    assert_eq!(
        before,
        (
            std::fs::read(user_file(&ui)).unwrap(),
            std::fs::read(ui.brain.join(".fbrain.toml")).unwrap()
        )
    );
}

#[test]
fn a_brain_with_no_auto_approve_table_gets_one_only_when_something_changes() {
    let sb = Sandbox::new();
    let b = brain_with(&sb, "", &[("a.md", "# A\n")]);
    let ui = start_with(sb, b);
    // No user config yet: the page still opens, and saving creates it.
    let page = get(&ui, "/settings");
    assert_eq!(page.status, 200);
    assert!(page.body.contains("Not configured."), "{}", page.body);
    let form: Vec<(String, String)> = vec![
        ("aa_present".into(), "1".into()),
        ("aa_ops".into(), "add".into()),
        ("aa_ops".into(), "update".into()),
        (
            "aa_paths".into(),
            "projects/*/work-log/**\nprojects/*/lessons/**".into(),
        ),
        ("aa_max_conflict_score".into(), "0.75".into()),
        ("aa_max_bytes".into(), "8000".into()),
        ("aa_undo_days".into(), "7".into()),
        ("aa_model_check".into(), "off".into()),
    ];
    assert!(send(&ui, "/settings/preview", &form)
        .body
        .contains("Nothing to change"));
    // Turning it on adds the table; the rest of the file is as it was.
    let on = with(&form, &[("aa_enabled", "1")]);
    let p = send(&ui, "/settings/preview", &on);
    assert!(
        p.body.contains("[auto_approve]") && p.body.contains("enabled = true"),
        "{}",
        p.body
    );
    let k = "name=\"old_brain\" value=\"";
    let at = p.body.find(k).unwrap() + k.len();
    let mut confirm = on.clone();
    confirm.push(("old_brain".into(), p.body[at..at + 64].into()));
    confirm.push(("old_user".into(), String::new()));
    assert_eq!(send(&ui, "/settings/save", &confirm).status, 303);
    assert_eq!(
        read(&ui.brain, ".fbrain.toml"),
        "name = \"uimore\"\n\n[auto_approve]\nenabled = true\n"
    );
    assert!(!ui.sb.root.join("config/config.toml").exists());
}

#[test]
fn the_settings_posts_need_our_own_origin_and_only_a_post() {
    let ui = settings_ui();
    let before = (
        std::fs::read(user_file(&ui)).unwrap(),
        std::fs::read(ui.brain.join(".fbrain.toml")).unwrap(),
    );
    let pairs = [("aa_undo_days", "9"), ("aa_present", "1")];
    for route in ["/settings/preview", "/settings/save"] {
        for from in [
            None,
            Some(("Origin", "http://evil.example".to_string())),
            Some(("Origin", "null".to_string())),
            Some((
                "Origin",
                format!("http://127.0.0.1:{}", ui.port.wrapping_add(1)),
            )),
        ] {
            let r = post_from(&ui, route, &pairs, from.clone());
            assert_eq!(r.status, 403, "{route} {from:?}");
        }
        assert_eq!(get(&ui, route).status, 405, "{route}");
    }
    assert_eq!(
        before,
        (
            std::fs::read(user_file(&ui)).unwrap(),
            std::fs::read(ui.brain.join(".fbrain.toml")).unwrap()
        )
    );
}

#[test]
fn hostile_text_in_the_settings_is_shown_as_text() {
    let hostile = "<script>alert(1)</script><b>boom</b>\"'";
    let sb = Sandbox::new();
    let b = brain_with(&sb, "", &[("a.md", "# A\n")]);
    write(
        &sb.root.join("config"),
        "config.toml",
        &format!(
            "[[brain]]\nname = \"a<img/src=x/onerror=alert(1)>\"\npath = '{}'\n",
            b.display()
        ),
    );
    let ui = start_with(sb, b);
    let r = get(&ui, "/settings");
    assert_eq!(r.status, 200);
    assert_inert(&r.body, "/settings");
    assert!(
        r.body.contains("a&lt;img/src=x/onerror=alert(1)&gt;"),
        "{}",
        r.body
    );
    let form = vec![
        ("brain_a_0".to_string(), hostile.to_string()),
        ("brain_b_0".to_string(), hostile.to_string()),
        ("default".to_string(), hostile.to_string()),
        ("aa_present".to_string(), "1".to_string()),
        ("aa_paths".to_string(), hostile.to_string()),
        ("proj_a_0".to_string(), hostile.to_string()),
        ("proj_b_0".to_string(), format!("</textarea>{hostile}")),
        ("aa_max_conflict_score".to_string(), hostile.to_string()),
    ];
    let r = send(&ui, "/settings/preview", &form);
    assert_eq!(r.status, 422);
    assert_inert(&r.body, "preview with errors");
    assert!(
        r.body.contains("&lt;/textarea&gt;&lt;script&gt;"),
        "{}",
        r.body
    );
    // A valid change with hostile values reaches the confirm page, where they are in hidden fields.
    let ok = vec![
        (
            "brain_a_0".to_string(),
            "<script>alert(1)</script>".to_string(),
        ),
        ("brain_b_0".to_string(), ui.brain.display().to_string()),
        (
            "default".to_string(),
            "<script>alert(1)</script>".to_string(),
        ),
    ];
    let r = send(&ui, "/settings/preview", &ok);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_inert(&r.body, "confirm page");
}

// ---------- finish ----------

#[test]
fn the_signature_font_is_a_fixed_asset_from_the_binary_and_the_css_uses_it() {
    let ui = notes_ui();
    let r = get(&ui, "/assets/homemade-apple.woff2");
    assert_eq!(r.status, 200);
    assert_eq!(r.headers["content-type"], "font/woff2");
    // The body arrives chunked: skip the size line.
    let font = r
        .body
        .trim_start_matches(|c: char| c.is_ascii_hexdigit())
        .trim_start_matches("\r\n");
    assert!(
        font.starts_with("wOF2"),
        "{:?}",
        font.chars().take(12).collect::<String>()
    );
    assert!(r.body.len() > 10_000);
    assert_eq!(r.headers["x-content-type-options"], "nosniff");
    let css = get(&ui, "/assets/app.css").body;
    assert!(
        css.contains("@font-face") && css.contains("url(\"/assets/homemade-apple.woff2\")"),
        "{css}"
    );
    assert!(
        css.contains("\"Homemade Apple\"") && css.contains("cursive;"),
        "{css}"
    );
    assert!(!css.contains("Georgia"));
    // No side stripes: no coloured left border or inset bar anywhere.
    assert!(
        !css.contains("border-left: 3px solid var(--warn)")
            && !css.contains("border-left: 4px")
            && !css.contains("inset 3px"),
        "{css}"
    );
    // The page never loads the font from anywhere else.
    assert!(!css.contains("googleapis") && !css.contains("gstatic"));
}

#[test]
fn a_note_does_not_repeat_its_title_as_the_first_heading() {
    let ui = notes_ui();
    let b = get(&ui, &format!("/notes/{NOTES}")).body;
    assert!(b.contains("<h1>Shop notes</h1>"), "{b}");
    assert!(!b.contains("<h2>Shop notes</h2>"), "{b}");
    assert!(b.contains("The shop sells tea and cake."));
    // A note whose first heading is something else keeps it.
    let sb = Sandbox::new();
    let br = brain_with(
        &sb,
        "",
        &[("t.md", &note("title: Real title\n", "# Another\n\nbody\n"))],
    );
    let ui = start_with(sb, br);
    assert!(get(&ui, "/notes/t.md").body.contains("<h2>Another</h2>"));
}

#[test]
fn a_search_snippet_is_plain_text_without_the_title_or_markdown() {
    let sb = Sandbox::new();
    let b = brain_with(
        &sb,
        "",
        &[("q.md", &note("status: active\n", "# Pelican habits\n\n## Diet\n\nPelicans eat [[fish]] and see [the guide](https://x.example/g).\n"))],
    );
    let ui = start_with(sb, b);
    let page = get(&ui, "/search?q=pelicans").body;
    assert!(page.contains("<p class=\"snip\">"), "{page}");
    let snip = &page[page.find("<p class=\"snip\">").unwrap()..];
    let snip = &snip[..snip.find("</p>").unwrap()];
    assert!(
        !snip.contains('#')
            && !snip.contains("[[")
            && !snip.contains("](")
            && !snip.starts_with("<p class=\"snip\">Pelican habits"),
        "{snip}"
    );
    assert!(
        snip.contains("Pelicans eat fish and see the guide."),
        "{snip}"
    );
    assert!(page.contains("score 0."), "{page}");
    // The submit button is an ordinary one.
    assert!(
        page.contains("<button class=\"btn\" type=\"submit\">Search</button>"),
        "{page}"
    );
}

/// The fields a browser would post for the first form on `page` that posts to `action`: text and
/// hidden inputs, checked checkboxes, textareas and the selected option of each select. Line
/// breaks go out as CRLF, as browsers send them.
fn browser_form(page: &str, action: &str) -> Vec<(String, String)> {
    let unesc = |s: &str| {
        s.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&")
    };
    let attr = |tag: &str, a: &str| -> Option<String> {
        let k = format!(" {a}=\"");
        let at = tag.find(&k)? + k.len();
        Some(unesc(&tag[at..at + tag[at..].find('"')?]))
    };
    let start = page
        .find(&format!("action=\"{action}\""))
        .unwrap_or_else(|| panic!("no form posts to {action}"));
    let form = &page[start..start + page[start..].find("</form>").unwrap()];
    let mut out = Vec::new();
    let mut rest = form;
    while let Some(i) = rest.find('<') {
        rest = &rest[i..];
        let end = rest.find('>').unwrap();
        let tag = &rest[..=end];
        if tag.starts_with("<input") {
            if let Some(name) = attr(tag, "name") {
                let checkbox = tag.contains("type=\"checkbox\"");
                if !checkbox || tag.contains(" checked") {
                    out.push((name, attr(tag, "value").unwrap_or_default()));
                }
            }
        } else if tag.starts_with("<textarea") {
            let body = &rest[end + 1..];
            let text = &body[..body.find("</textarea>").unwrap()];
            out.push((attr(tag, "name").unwrap(), unesc(text)));
        } else if tag.starts_with("<select") {
            let body = &rest[end + 1..];
            let opts = &body[..body.find("</select>").unwrap()];
            let chosen = opts
                .split("<option")
                .skip(1)
                .find(|o| o.contains(" selected"))
                .or_else(|| opts.split("<option").nth(1))
                .unwrap();
            out.push((
                attr(tag, "name").unwrap(),
                attr(&format!(" {chosen}"), "value").unwrap(),
            ));
        }
        rest = &rest[end + 1..];
    }
    out.into_iter()
        .map(|(k, v)| (k, v.replace("\r\n", "\n").replace('\n', "\r\n")))
        .collect()
}

#[test]
fn enabling_automatic_approval_on_the_page_sticks_after_save() {
    let sb = Sandbox::new();
    let b = brain_with(
        &sb,
        "\n[projects.shop]\nrepos = [\"/tmp/shop\"]\n\n[projects.blog]\nrepos = [\"/tmp/blog\"]\n",
        &[("a.md", "# A\n")],
    );
    let user = format!(
        "default = \"uimore\"\n\n[[brain]]\nname = \"uimore\"\npath = '{}'\n",
        b.display()
    );
    write(&sb.root.join("config"), "config.toml", &user);
    let ui = start_with(sb, b);
    let page = get(&ui, "/settings").body;
    assert!(!page.contains("name=\"aa_enabled\" value=\"1\" checked"));
    let mut f = browser_form(&page, "/settings/preview");
    f.push(("aa_enabled".into(), "1".into()));
    let p = send(&ui, "/settings/preview", &f);
    assert_eq!(p.status, 200, "{}", p.body);
    let confirm = browser_form(&p.body, "/settings/save");
    let s = send(&ui, "/settings/save", &confirm);
    assert_eq!(s.status, 303, "{}", s.body);
    let after = get(&ui, &location(&s)).body;
    assert!(
        after.contains("name=\"aa_enabled\" value=\"1\" checked"),
        "file: {}\npage: {after}",
        read(&ui.brain, ".fbrain.toml")
    );
}
