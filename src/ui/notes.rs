//! The notes screens: the tree by folder with a status filter, and one note with its frontmatter,
//! rendered text, links, backlinks and history. Private notes are shown and marked.

use super::data;
use super::decide::{draw, stat};
use super::diff;
use super::html::{enc, esc};
use super::md::{self, note_href, Links};
use super::views::{self, Screen};
use super::{field, Reply, State};
use crate::brain::Brain;
use crate::links::{LinkGraph, Resolution};
use crate::note::{split_frontmatter, Note, Status};
use std::collections::BTreeMap;

/// The statuses the filter offers, in order.
pub const FILTERS: [&str; 6] = [
    "active",
    "superseded",
    "invalidated",
    "expired",
    "stale",
    "done",
];

/// A note's status as the tree shows it: the file's own, except that an active note whose
/// `valid_to` has passed is expired.
pub fn status_of(n: &Note, today: &str) -> &'static str {
    match n.fm.status {
        Status::Active => match n.fm.valid_to.as_deref().and_then(|d| d.get(..10)) {
            Some(d) if d < today => "expired",
            _ => "active",
        },
        Status::Done => "done",
        Status::Stale => "stale",
        Status::Superseded => "superseded",
        Status::Invalidated => "invalidated",
    }
}

pub struct Item {
    pub note: Note,
    pub status: &'static str,
    pub size: u64,
}

/// Every note of the brain, parsed, in path order.
pub fn load(brain: &Brain) -> anyhow::Result<Vec<Item>> {
    let today = data::utc_date(data::now_secs());
    let mut out = Vec::new();
    for r in brain.notes()? {
        let Ok(text) = std::fs::read_to_string(&r.abs_path) else {
            continue;
        };
        let note = Note::parse(&r.rel_path, &text);
        out.push(Item {
            status: status_of(&note, &today),
            size: r.size,
            note,
        });
    }
    out.sort_by(|a, b| a.note.rel_path.cmp(&b.note.rel_path));
    Ok(out)
}

fn tags(n: &Note) -> String {
    let mut out = String::new();
    if n.is_private() {
        out.push_str(" <span class=\"tag private\">private</span>");
    }
    if n.is_protected() {
        out.push_str(" <span class=\"tag prot\">protected</span>");
    }
    out
}

fn status_chip(status: &str) -> String {
    if status == "active" {
        String::new()
    } else {
        format!(" <span class=\"st {status}\">{status}</span>")
    }
}

#[derive(Default)]
struct Dir<'a> {
    dirs: BTreeMap<&'a str, Dir<'a>>,
    notes: Vec<&'a Item>,
}

fn count(d: &Dir) -> usize {
    d.notes.len() + d.dirs.values().map(count).sum::<usize>()
}

fn draw_dir(d: &Dir, name: &str, open: bool, out: &mut String) {
    for (n, sub) in &d.dirs {
        out.push_str(&format!(
            "<li><details{}><summary><span class=\"folder\">{}/</span> <span class=\"n\">{}</span></summary>\n<ul>\n",
            if open { " open" } else { "" },
            esc(n),
            count(sub)
        ));
        draw_dir(sub, n, open, out);
        out.push_str("</ul>\n</details></li>\n");
    }
    for it in &d.notes {
        let n = &it.note;
        let file = n.rel_path.rsplit('/').next().unwrap_or(&n.rel_path);
        out.push_str(&format!(
            "<li class=\"leaf\"><a href=\"{}\"><b>{}</b></a> <code>{}</code>{}{}</li>\n",
            note_href(&n.rel_path),
            esc(&n.title),
            esc(file),
            status_chip(it.status),
            tags(n)
        ));
    }
    let _ = name;
}

/// `GET /notes`
pub fn list(state: &State, query: &[(String, String)]) -> Reply {
    let items = match load(&state.brain) {
        Ok(i) => i,
        Err(e) => {
            return page(
                state,
                "Notes",
                &format!(
                    "{}<p class=\"alert\">The notes cannot be read: {}</p>",
                    views::heading("Notes"),
                    esc(&format!("{e:#}"))
                ),
            )
        }
    };
    let want = field(query, "status").filter(|s| FILTERS.contains(s));
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for it in &items {
        *counts.entry(it.status).or_default() += 1;
    }
    let mut out = views::heading("Notes");
    out.push_str("<nav class=\"filters\" aria-label=\"Filter by status\">\n");
    let chip = |label: &str, href: &str, n: usize, on: bool| {
        format!(
            "<a class=\"filter{}\" href=\"{href}\"{}>{label} <span class=\"n\">{n}</span></a>\n",
            if on { " on" } else { "" },
            if on { " aria-current=\"true\"" } else { "" }
        )
    };
    out.push_str(&chip("All", "/notes", items.len(), want.is_none()));
    for f in FILTERS {
        out.push_str(&chip(
            f,
            &format!("/notes?status={f}"),
            counts.get(f).copied().unwrap_or(0),
            want == Some(f),
        ));
    }
    out.push_str("</nav>\n");
    let shown: Vec<&Item> = items
        .iter()
        .filter(|i| want.is_none_or(|w| i.status == w))
        .collect();
    if shown.is_empty() {
        out.push_str("<p class=\"plain\">No notes match.</p>");
        return page(state, "Notes", &out);
    }
    let mut root = Dir::default();
    for it in &shown {
        let mut d = &mut root;
        let mut parts = it.note.rel_path.split('/').peekable();
        while let Some(p) = parts.next() {
            if parts.peek().is_some() {
                d = d.dirs.entry(p).or_default();
            }
        }
        d.notes.push(it);
    }
    out.push_str(&format!(
        "<p class=\"sub\">{} {}</p>\n<ul class=\"tree\">\n",
        shown.len(),
        if shown.len() == 1 { "note" } else { "notes" }
    ));
    // A long tree opens one level only; a filtered or short one opens fully.
    draw_dir(&root, "", shown.len() <= 80 || want.is_some(), &mut out);
    out.push_str("</ul>");
    page(state, "Notes", &out)
}

fn page(state: &State, title: &str, body: &str) -> Reply {
    Reply::html(
        200,
        views::frame(Screen::Notes, title, &state.ctx(), "wide", "", body),
    )
}

fn problem(state: &State, status: u16, title: &str, text: &str) -> Reply {
    let body = format!(
        "{}<p>{}</p>\n<p><a href=\"/notes\">Back to the notes</a></p>",
        views::heading(title),
        esc(text)
    );
    Reply::html(
        status,
        views::frame(Screen::Notes, title, &state.ctx(), "", "", &body),
    )
}

fn yaml_cell(v: &serde_norway::Value) -> String {
    use serde_norway::Value;
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Sequence(l) => l.iter().map(yaml_cell).collect::<Vec<_>>().join(", "),
        other => serde_norway::to_string(other)
            .unwrap_or_default()
            .trim()
            .to_string(),
    }
}

/// The frontmatter of `raw` as a table, as the file has it.
fn frontmatter_table(raw: &str) -> String {
    let (yaml, _) = split_frontmatter(raw.strip_prefix('\u{feff}').unwrap_or(raw));
    let Some(yaml) = yaml.filter(|y| !y.trim().is_empty()) else {
        return "<p class=\"plain\">No frontmatter.</p>\n".to_string();
    };
    match serde_norway::from_str::<serde_norway::Value>(&yaml) {
        Ok(serde_norway::Value::Mapping(m)) => {
            let mut out = String::from(
                "<table class=\"fm\">\n<caption class=\"sr\">Frontmatter</caption>\n<tbody>\n",
            );
            for (k, v) in &m {
                out.push_str(&format!(
                    "<tr><th scope=\"row\">{}</th><td>{}</td></tr>\n",
                    esc(&yaml_cell(k)),
                    esc(&yaml_cell(v))
                ));
            }
            out.push_str("</tbody>\n</table>\n");
            out
        }
        Ok(_) => "<p class=\"warn\">The frontmatter is not a list of keys.</p>\n".to_string(),
        Err(e) => format!(
            "<p class=\"warn\">The frontmatter does not parse: {}</p>\n",
            esc(e.to_string().lines().next().unwrap_or(""))
        ),
    }
}

fn target_of(r: Resolution) -> Option<String> {
    match r {
        Resolution::Resolved(p) | Resolution::ViaAlias(p) => Some(p),
        Resolution::Ambiguous(c) => c.into_iter().next(),
        Resolution::Missing => None,
    }
}

/// A note's text as markup: the table and the rendered body.
fn body_html(
    raw: &str,
    rel: &str,
    graph: &LinkGraph,
    rels: &std::collections::HashSet<&str>,
) -> String {
    let note = Note::parse(rel, raw);
    let wiki = |t: &str| target_of(graph.resolve(t, rel));
    let exists = |p: &str| rels.contains(p);
    let body = md::drop_leading_title(&note.body, &note.title);
    let text = md::render(
        &body,
        &Links {
            from: rel,
            wiki: &wiki,
            exists: &exists,
        },
    );
    format!(
        "<section class=\"fmwrap\" aria-labelledby=\"fm-h\"><h2 id=\"fm-h\">Frontmatter</h2>\n{}</section>\n<article class=\"md\" aria-label=\"Note text\">\n{text}</article>\n",
        frontmatter_table(raw)
    )
}

/// `GET /notes/<path>`, with `?v=<sha>` for a version and `?diff=<sha>` for a version against the
/// current text.
pub fn show(state: &State, raw_path: &str, query: &[(String, String)]) -> Reply {
    let brain = &state.brain;
    let Some(note) = data::note(brain, raw_path) else {
        return problem(
            state,
            404,
            "No such note",
            "This brain has no note at that path.",
        );
    };
    let rel = note.rel_path.clone();
    let Ok(raw) = std::fs::read_to_string(brain.path.join(&rel)) else {
        return problem(state, 404, "No such note", "That note cannot be read.");
    };
    let items = load(brain).unwrap_or_default();
    let notes: Vec<Note> = items.iter().map(|i| i.note.clone()).collect();
    let graph = LinkGraph::build(&notes);
    let rels: std::collections::HashSet<&str> = notes.iter().map(|n| n.rel_path.as_str()).collect();
    let history = data::history(brain, &rel);
    let pick = |name: &str| {
        field(query, name).and_then(|sha| {
            let known = history
                .as_ref()
                .is_some_and(|h| h.iter().any(|v| v.sha == sha));
            known.then(|| sha.to_string())
        })
    };
    let version = pick("v");
    let against = pick("diff");
    let today = data::utc_date(data::now_secs());
    let me = format!("{}/", note_href(&rel));
    let me = me.trim_end_matches('/').to_string();

    let mut out = format!(
        "<p class=\"crumbs-plain\"><a href=\"/notes\">Notes</a></p>\n<header class=\"rv-head\">\n<p class=\"path\"><code>{}</code>{}</p>\n<h1>{}</h1>\n<p class=\"facts\"><span class=\"st {s}\">{s}</span></p>\n</header>\n",
        esc(&rel),
        tags(&note),
        esc(&note.title),
        s = status_of(&note, &today)
    );
    let shown_raw: String;
    if let Some(sha) = &version {
        match data::version_text(brain, sha, &rel) {
            Some(text) => {
                let v = history
                    .as_ref()
                    .and_then(|h| h.iter().find(|v| v.sha == *sha))
                    .expect("picked from the history");
                out.push_str(&format!(
                    "<p class=\"notice\">Version of {} {} UTC, <code>{}</code>: {}. <a href=\"{me}\">Current text</a> <a href=\"{me}?diff={}\">Changes since</a></p>\n",
                    data::utc_date(v.at),
                    data::utc_time(v.at),
                    esc(&sha[..7]),
                    esc(&v.subject),
                    enc(sha)
                ));
                shown_raw = text;
            }
            None => {
                out.push_str("<p class=\"alert\">That version cannot be read.</p>\n");
                shown_raw = raw.clone();
            }
        }
    } else {
        shown_raw = raw.clone();
    }
    if let (Some(sha), None) = (&against, &version) {
        match data::version_text(brain, sha, &rel) {
            Some(old) => {
                let before = Note::parse(&rel, &old).body;
                let lines = diff::lines(&before, &note.body);
                out.push_str(&format!(
                    "<section class=\"diffwrap\" aria-labelledby=\"diff-h\">\n<h2 id=\"diff-h\">Changes from <code>{}</code> to now {}</h2>\n",
                    esc(&sha[..7]),
                    stat(&lines)
                ));
                if lines.iter().all(|l| l.kind == diff::Kind::Same) {
                    out.push_str("<p class=\"plain\">The text is the same.</p>\n");
                } else {
                    out.push_str(&format!(
                        "<div class=\"diff\" role=\"region\" aria-label=\"Diff\" tabindex=\"0\">\n{}</div>\n",
                        draw(&lines)
                    ));
                }
                out.push_str("</section>\n");
            }
            None => out.push_str("<p class=\"alert\">That version cannot be read.</p>\n"),
        }
    }
    out.push_str(&body_html(&shown_raw, &rel, &graph, &rels));

    // Links and backlinks of the note as it is now.
    let by_rel: std::collections::HashMap<&str, &Note> =
        notes.iter().map(|n| (n.rel_path.as_str(), n)).collect();
    let list = |title: &str, id: &str, rels: &[String]| {
        let mut s = format!("<section class=\"rel\" aria-labelledby=\"{id}\"><h2 id=\"{id}\">{title} <span class=\"n\">{}</span></h2>\n", rels.len());
        if rels.is_empty() {
            s.push_str("<p class=\"plain\">None.</p>\n");
        } else {
            s.push_str("<ul>\n");
            for r in rels {
                let n = by_rel.get(r.as_str());
                s.push_str(&format!(
                    "<li><a href=\"{}\">{}</a> <code>{}</code>{}</li>\n",
                    note_href(r),
                    esc(&n.map_or(r.clone(), |n| n.title.clone())),
                    esc(r),
                    n.map_or(String::new(), |n| tags(n))
                ));
            }
            s.push_str("</ul>\n");
        }
        s.push_str("</section>\n");
        s
    };
    out.push_str(&list("Links to", "out-h", graph.outgoing(&rel)));
    out.push_str(&list("Linked from", "back-h", graph.backlinks(&rel)));

    // History.
    out.push_str(
        "<section class=\"hist\" aria-labelledby=\"hist-h\"><h2 id=\"hist-h\">History</h2>\n",
    );
    match &history {
        None => out.push_str("<p class=\"plain\">History needs git, and this brain is not in a git repository.</p>\n"),
        Some(h) if h.is_empty() => out.push_str("<p class=\"plain\">This note has no commits yet.</p>\n"),
        Some(h) => {
            out.push_str("<ol class=\"versions\">\n");
            for (i, v) in h.iter().enumerate() {
                let sha = &v.sha;
                let on = version.as_deref() == Some(sha.as_str());
                out.push_str(&format!(
                    "<li{}><span class=\"when\">{} {}</span> <code>{}</code> <span class=\"subj\">{}</span> <span class=\"acts\">{}<a href=\"{me}?v={sha}\">View</a>{}</span></li>\n",
                    if on { " aria-current=\"true\"" } else { "" },
                    data::utc_date(v.at),
                    data::utc_time(v.at),
                    esc(&sha[..7]),
                    esc(&v.subject),
                    if i == 0 { "<span class=\"tag\">latest</span> " } else { "" },
                    if i == 0 { String::new() } else { format!(" <a href=\"{me}?diff={sha}\">Changes since</a>") }
                ));
            }
            out.push_str("</ol>\n");
        }
    }
    out.push_str("</section>\n");
    Reply::html(
        200,
        views::frame(
            Screen::Notes,
            &note.title,
            &state.ctx(),
            "wide note",
            "",
            &out,
        ),
    )
}
