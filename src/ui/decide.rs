//! The review page: one proposal, full width, with the diff against the note and the witness
//! line that carries the decision. Every decision goes through `review::apply`, the code the CLI
//! uses; this module only reads the form, calls it and shows what it said.

use super::data::{self, Queued};
use super::diff::{self, Kind, Row};
use super::html::{enc, esc, esc_text};
use super::inbox::kind_chip;
use super::views::{self, Screen};
use super::{field, Flash, Reply, State};
use crate::brain::Brain;
use crate::proposals::{self, Op, Proposal};
use crate::review::{self, Applied, Decision, Incomplete, Protected};

/// A line saying what the last decision did, shown once on the page that follows it.
pub fn notice(f: &Flash) -> String {
    let class = if f.ok { "notice" } else { "notice bad" };
    format!(
        "<p class=\"{class}\" role=\"status\">{}</p>\n",
        esc(&f.text)
    )
}

/// What the page shows besides the proposal.
enum Mode {
    Plain,
    /// The editor; the text it starts with (the proposal's body when `None`).
    Edit(Option<String>),
    Merge,
}

/// A decision that touches a protected note and waits for its name to be typed.
struct Confirm {
    decision: &'static str,
    /// The protected note.
    rel: String,
    /// What the form carries along.
    body: Option<String>,
    rel_path: Option<String>,
}

struct Opts {
    mode: Mode,
    /// A note to show beside the proposal.
    with: Option<String>,
    /// The merge search.
    q: String,
    flash: Option<Flash>,
    error: Option<String>,
    confirm: Option<Confirm>,
}

impl Opts {
    fn plain() -> Opts {
        Opts {
            mode: Mode::Plain,
            with: None,
            q: String::new(),
            flash: None,
            error: None,
            confirm: None,
        }
    }
}

/// `GET /review/<id>`
pub fn show(state: &State, id: &str, query: &[(String, String)]) -> Reply {
    let mode = match field(query, "mode") {
        Some("edit") => Mode::Edit(None),
        Some("merge") => Mode::Merge,
        _ => Mode::Plain,
    };
    render(
        state,
        id,
        Opts {
            mode,
            with: field(query, "with").map(String::from),
            q: field(query, "q").unwrap_or("").trim().to_string(),
            flash: state.flash_of(query),
            ..Opts::plain()
        },
        200,
    )
}

/// A page in the rail for something that went wrong or is gone.
fn problem(state: &State, status: u16, title: &str, text: &str) -> Reply {
    let body = format!(
        "{}<p>{}</p>\n<p><a href=\"/\">Back to the inbox</a></p>",
        views::heading(title),
        esc(text)
    );
    Reply::html(
        status,
        views::frame(Screen::Inbox, title, &state.ctx(), "", "", &body),
    )
}

fn gone(state: &State) -> Reply {
    problem(
        state,
        404,
        "Not in the inbox",
        "That proposal is not in the inbox. It may already be decided.",
    )
}

fn render(state: &State, id: &str, opts: Opts, status: u16) -> Reply {
    let brain = &state.brain;
    let queue = match data::queue(brain) {
        Ok(q) => q,
        Err(e) => {
            return problem(
                state,
                500,
                "Error",
                &format!("The inbox cannot be read: {e:#}"),
            )
        }
    };
    let Some(idx) = queue.iter().position(|q| q.id() == id) else {
        return gone(state);
    };
    let prev = idx.checked_sub(1).map(|i| queue[i].id());
    let next = queue.get(idx + 1).map(Queued::id);
    let mut out = crumbs(idx, queue.len(), prev, next);
    if let Some(why) = &opts.error {
        out.push_str(&format!(
            "<p class=\"alert\" role=\"alert\">{}</p>\n",
            esc(why)
        ));
    }
    let title;
    match &queue[idx] {
        Queued::Ready(p) => {
            title = data::title_of(brain, p);
            out.push_str(&header(brain, p, &title));
            match &opts.mode {
                Mode::Edit(text) => out.push_str(&editor(id, p, text.as_deref())),
                Mode::Merge => out.push_str(&merge_picker(state, id, p, &opts.q)),
                Mode::Plain => {}
            }
            out.push_str(&changes(brain, p));
            if let Some(with) = &opts.with {
                out.push_str(&side_by_side(brain, p, with));
            }
        }
        Queued::Unreadable { reason, .. } => {
            title = "Unreadable proposal".to_string();
            out.push_str(&format!(
                "<header class=\"rv-head\">\n<p class=\"path\"><code>inbox/{}.md</code></p>\n<h1>{}</h1>\n<p class=\"facts\">{}</p>\n<p class=\"alert\">fbrain cannot read this file as a proposal: {}</p>\n<p class=\"why\">You can reject it. Rejecting deletes the file.</p>\n</header>\n",
                esc(id),
                esc(&title),
                kind_chip(None),
                esc(reason)
            ));
        }
    }
    let readable = matches!(queue[idx], Queued::Ready(_));
    out.push_str(&witness(id, readable, &opts));
    out.push_str(HELP);
    let head = next.map_or(String::new(), |n| {
        format!("<link rel=\"prefetch\" href=\"/review/{}\">\n", enc(n))
    });
    Reply::html(
        status,
        views::frame(
            Screen::Inbox,
            &format!("Review: {title}"),
            &state.ctx(),
            "wide rv",
            &head,
            &out,
        ),
    )
}

fn crumbs(idx: usize, total: usize, prev: Option<&str>, next: Option<&str>) -> String {
    let link = |to: Option<&str>, rel: &str, key: &str, text: &str| match to {
        Some(id) => format!(
            "<a rel=\"{rel}\" data-key=\"{key}\" href=\"/review/{}\">{text} <kbd>{key}</kbd></a>",
            enc(id)
        ),
        None => format!("<span class=\"off\">{text} <kbd>{key}</kbd></span>"),
    };
    format!(
        "<nav class=\"crumbs\" aria-label=\"Proposals\"><a href=\"/\">Inbox</a><span class=\"pos\">{} of {total}</span><span class=\"step\">{}{}</span></nav>\n",
        idx + 1,
        link(prev, "prev", "k", "Previous"),
        link(next, "next", "j", "Next")
    )
}

/// What may be wrong with approving this now.
fn warnings(brain: &Brain, p: &Proposal) -> Vec<String> {
    let mut out = Vec::new();
    let target = match proposals::note_target(brain, &p.input.target, "target") {
        Ok(rel) => rel,
        Err(e) => {
            out.push(format!("The target path is refused: {e:#}"));
            return out;
        }
    };
    let file = brain.path.join(&target);
    let exists = file.is_file();
    match (p.input.op, exists) {
        (Op::Add, true) => out.push(
            "This note exists already, so adding it is likely to be refused. Edit it as an update, or merge into it."
                .to_string(),
        ),
        (Op::Update | Op::Invalidate, false) => {
            out.push("The target note does not exist (any more).".to_string())
        }
        _ => {}
    }
    // From the history, not the file's timestamp (a checkout touches every file): the note has a
    // commit newer than the time in the proposal's id. Without git there is no such warning.
    if exists
        && data::stamp_of(&p.id).is_some_and(|since| data::changed_since(brain, &target, since))
    {
        out.push(
            "Stale: this note changed after the proposal was written. The diff is against its current text."
                .to_string(),
        );
    }
    if let Some(old) = &p.input.supersedes {
        if data::note(brain, old).is_none() {
            out.push(format!("The note it would supersede cannot be read: {old}"));
        }
    }
    out
}

fn tags(note: Option<&crate::note::Note>) -> String {
    let mut out = String::new();
    if let Some(n) = note {
        if n.is_private() {
            out.push_str(" <span class=\"tag private\">private</span>");
        }
        if n.is_protected() {
            out.push_str(" <span class=\"tag prot\">protected</span>");
        }
    }
    out
}

fn header(brain: &Brain, p: &Proposal, title: &str) -> String {
    let target = data::target_note(brain, p);
    let age = data::proposed_at(brain, &p.id)
        .map(|t| format!("{} ago", data::age_text((data::now_secs() - t).max(0))))
        .unwrap_or_else(|| "at an unknown time".to_string());
    let mut out = format!(
        "<header class=\"rv-head\">\n<p class=\"path\"><code>{}</code>{}</p>\n<h1>{}</h1>\n<p class=\"facts\">{}<span>from <b>{}</b></span><span>source <b>{}</b></span><span>proposed <b>{}</b></span></p>\n",
        esc(&p.input.target),
        tags(target.as_ref()),
        esc(title),
        kind_chip(Some(p.input.op)),
        esc(&p.input.proposed_by),
        esc(&p.input.source),
        esc(&age)
    );
    if let Some(old) = &p.input.supersedes {
        out.push_str(&format!(
            "<p class=\"facts\"><span>supersedes <code>{}</code></span></p>\n",
            esc(old)
        ));
    }
    for w in warnings(brain, p) {
        out.push_str(&format!("<p class=\"warn\">{}</p>\n", esc(&w)));
    }
    if target.as_ref().is_some_and(|n| n.is_protected()) {
        out.push_str("<p class=\"warn\">This note is protected. Approving asks you to type its path first.</p>\n");
    }
    let why = if p.input.rationale.trim().is_empty() {
        "(none given)"
    } else {
        &p.input.rationale
    };
    out.push_str(&format!("<p class=\"why\"><b>Why</b> {}</p>\n", esc(why)));
    out.push_str(&similar(brain, p));
    out.push_str("</header>\n");
    out
}

fn similar(brain: &Brain, p: &Proposal) -> String {
    let strong = data::strong_score(brain);
    let mut out = String::from(
        "<section class=\"sim\" aria-labelledby=\"sim-h\">\n<h2 id=\"sim-h\">Similar notes</h2>\n",
    );
    if p.conflicts.is_empty() {
        out.push_str("<p class=\"sub\">No similar notes were found.</p>\n</section>\n");
        return out;
    }
    out.push_str("<ul>\n");
    for c in &p.conflicts {
        let note = data::note(brain, &c.rel_path);
        let chip = if c.score >= strong {
            " <span class=\"tag strong\">strong</span>"
        } else {
            ""
        };
        out.push_str(&format!(
            "<li><code>{}</code><span class=\"score\">{:.2}</span>{chip}{} <a href=\"/review/{}?with={}#side\">Side by side</a></li>\n",
            esc(&c.rel_path),
            c.score,
            tags(note.as_ref()),
            enc(&p.id),
            enc(&c.rel_path)
        ));
    }
    out.push_str("</ul>\n</section>\n");
    out
}

/// A drawn diff: both line numbers, a `+` or `-` (so colour is never the only cue), the text with
/// its changed words marked.
pub(super) fn draw(lines: &[diff::Line]) -> String {
    let mut out = String::new();
    for row in diff::rows(lines, 3) {
        match row {
            Row::Gap(n) => out.push_str(&format!(
                "<div class=\"dl gap\"><span class=\"x\">{n} unchanged lines</span></div>\n"
            )),
            Row::Line(l) => {
                let (class, mark) = match l.kind {
                    Kind::Same => ("same", " "),
                    Kind::Add => ("add", "+"),
                    Kind::Del => ("del", "-"),
                };
                let num = |n: Option<usize>| n.map_or(String::new(), |n| n.to_string());
                let text = if l.segs.is_empty() {
                    esc(&l.text)
                } else {
                    l.segs
                        .iter()
                        .map(|s| {
                            if s.changed {
                                format!("<mark class=\"w\">{}</mark>", esc(&s.text))
                            } else {
                                esc(&s.text)
                            }
                        })
                        .collect()
                };
                out.push_str(&format!(
                    "<div class=\"dl {class}\"><span class=\"g\">{}</span><span class=\"g\">{}</span><span class=\"m\">{mark}</span><span class=\"x\">{text}</span></div>\n",
                    num(l.old),
                    num(l.new)
                ));
            }
        }
    }
    out
}

pub(super) fn stat(lines: &[diff::Line]) -> String {
    let n = |k| lines.iter().filter(|l| l.kind == k).count();
    format!(
        "<span class=\"stat\"><span class=\"plus\">+{}</span> <span class=\"minus\">-{}</span></span>",
        n(Kind::Add),
        n(Kind::Del)
    )
}

/// The diff of the proposed text against the note as it is now.
fn changes(brain: &Brain, p: &Proposal) -> String {
    if p.input.op == Op::Invalidate {
        return "<section class=\"diffwrap\" aria-labelledby=\"diff-h\">\n<h2 id=\"diff-h\">Changes</h2>\n<p class=\"plain\">Approving marks the note invalidated and ends its validity today. The text is not changed.</p>\n</section>\n".to_string();
    }
    let current = data::target_note(brain, p).map(|n| n.body);
    let (new, dropped) = review::applied_body(&p.input.body);
    let lines = diff::lines(current.as_deref().unwrap_or(""), &new);
    let what = if current.is_some() {
        "against the note as it is now"
    } else {
        "the whole text is new"
    };
    let mut out = format!(
        "<section class=\"diffwrap\" aria-labelledby=\"diff-h\">\n<h2 id=\"diff-h\">Changes {}</h2>\n<p class=\"sub\">{what}</p>\n",
        stat(&lines)
    );
    if dropped {
        out.push_str("<p class=\"warn\">The proposal starts with a frontmatter block. It is dropped; only the text below is written.</p>\n");
    }
    if lines.is_empty() {
        out.push_str("<p class=\"plain\">The proposed text is empty.</p>\n");
    } else if lines.iter().all(|l| l.kind == Kind::Same) {
        out.push_str("<p class=\"plain\">The proposed text is the same as the note.</p>\n");
    } else {
        out.push_str(&format!(
            "<div class=\"diff\" role=\"region\" aria-label=\"Diff\" tabindex=\"0\">\n{}</div>\n",
            draw(&lines)
        ));
    }
    if matches!(p.input.op, Op::Add | Op::Update) {
        match review::map_repo_config(brain, p, &p.input.target) {
            Ok(Some(ch)) => {
                let cl = diff::lines(&ch.before.unwrap_or_default(), &ch.after);
                out.push_str(&format!(
                    "<h2>Also changes <code>.fbrain.toml</code> {}</h2>\n<div class=\"diff\" role=\"region\" aria-label=\"Config diff\" tabindex=\"0\">\n{}</div>\n",
                    stat(&cl),
                    draw(&cl)
                ));
            }
            Ok(None) => {}
            Err(e) => out.push_str(&format!(
                "<p class=\"warn\">map_repo is refused: {}</p>\n",
                esc(&format!("{e:#}"))
            )),
        }
    }
    out.push_str("</section>\n");
    out
}

/// A similar note beside the proposed text.
fn side_by_side(brain: &Brain, p: &Proposal, with: &str) -> String {
    let Some(note) = data::note(brain, with) else {
        return "<p class=\"warn\" id=\"side\">That note cannot be shown.</p>\n".to_string();
    };
    let (new, _) = review::applied_body(&p.input.body);
    format!(
        "<section class=\"sbs\" id=\"side\" aria-labelledby=\"side-h\">\n<h2 id=\"side-h\">Side by side <a class=\"close\" href=\"/review/{id}\">Close</a></h2>\n<div class=\"cols\">\n<div><h3>Proposed text</h3>\n<pre>{}</pre></div>\n<div><h3><code>{}</code>{}</h3>\n<pre>{}</pre></div>\n</div>\n</section>\n",
        esc_text(&new),
        esc(&note.rel_path),
        tags(Some(&note)),
        esc_text(&note.body),
        id = enc(&p.id)
    )
}

fn editor(id: &str, p: &Proposal, text: Option<&str>) -> String {
    let start = text.map_or_else(|| review::applied_body(&p.input.body).0, str::to_string);
    format!(
        "<section class=\"editor\" aria-labelledby=\"edit-h\">\n<h2 id=\"edit-h\">Edit the text, then approve it</h2>\n<form method=\"post\" action=\"/review/{}\">\n<input type=\"hidden\" name=\"decision\" value=\"edit\">\n<label class=\"sr\" for=\"body\">Note text</label>\n<textarea id=\"body\" name=\"body\" rows=\"16\" spellcheck=\"true\">{}</textarea>\n<p class=\"row\"><button class=\"btn primary\" type=\"submit\">Approve the edited text</button> <a class=\"btn\" href=\"/review/{}\">Cancel</a></p>\n</form>\n</section>\n",
        enc(id),
        esc_text(&start),
        enc(id)
    )
}

fn merge_picker(state: &State, id: &str, p: &Proposal, q: &str) -> String {
    let brain = &state.brain;
    let mut out = format!(
        "<section class=\"merge\" aria-labelledby=\"merge-h\">\n<h2 id=\"merge-h\">Merge into another note</h2>\n<p class=\"sub\">The proposed text is added to the note you pick, and the proposal is removed.</p>\n<form class=\"find\" method=\"get\" action=\"/review/{}\">\n<input type=\"hidden\" name=\"mode\" value=\"merge\">\n<label for=\"q\">Find a note</label>\n<input id=\"q\" name=\"q\" type=\"search\" value=\"{}\" autocomplete=\"off\">\n<button class=\"btn\" type=\"submit\">Search</button>\n</form>\n",
        enc(id),
        esc(q)
    );
    // (path, title, detail, private)
    let mut picks: Vec<(String, String, String, bool)> = Vec::new();
    if q.is_empty() {
        for c in &p.conflicts {
            let n = data::note(brain, &c.rel_path);
            picks.push((
                c.rel_path.clone(),
                n.as_ref().map_or(String::new(), |n| n.title.clone()),
                format!("similar, {:.2}", c.score),
                n.is_some_and(|n| n.is_private()),
            ));
        }
        out.push_str("<h3>Similar notes</h3>\n");
    } else {
        match data::search(brain, &state.cache_dir, q) {
            Ok(found) => {
                for f in found {
                    picks.push((
                        f.rel_path,
                        f.title,
                        format!("{:.2}  {}", f.score, f.snippet),
                        f.private,
                    ));
                }
            }
            Err(e) => out.push_str(&format!(
                "<p class=\"warn\">The search failed: {}</p>\n",
                esc(&format!("{e:#}"))
            )),
        }
        out.push_str("<h3>Results</h3>\n");
    }
    if picks.is_empty() {
        out.push_str("<p class=\"sub\">Nothing to pick. Search for a note above.</p>\n");
    } else {
        out.push_str("<ul class=\"picks\">\n");
        for (rel, title, detail, private) in picks {
            out.push_str(&format!(
                "<li><div><b>{}</b> <code>{}</code>{}<p class=\"sub\">{}</p></div>\n<form method=\"post\" action=\"/review/{}\"><input type=\"hidden\" name=\"decision\" value=\"merge\"><input type=\"hidden\" name=\"rel_path\" value=\"{}\"><button class=\"btn\" type=\"submit\">Merge into this note</button></form></li>\n",
                esc(&title),
                esc(&rel),
                if private { " <span class=\"tag private\">private</span>" } else { "" },
                esc(&detail),
                enc(id),
                esc(&rel)
            ));
        }
        out.push_str("</ul>\n");
    }
    out.push_str(&format!(
        "<p><a class=\"btn\" href=\"/review/{}\">Cancel</a></p>\n</section>\n",
        enc(id)
    ));
    out
}

/// The decision bar: the witness line, then the choices.
fn witness(id: &str, readable: bool, opts: &Opts) -> String {
    let sig = match opts.flash.as_ref().filter(|f| f.ok) {
        Some(f) => format!(
            "<div class=\"sig\"><span class=\"lbl\">Just signed</span><span class=\"line\">{}</span><span class=\"meta\">{}</span></div>\n",
            esc(&f.text),
            data::utc_date(data::now_secs())
        ),
        None => "<div class=\"sig\"><span class=\"lbl\">Your signature</span><span class=\"line\"></span><span class=\"meta\">not signed</span></div>\n".to_string(),
    };
    let action = format!("/review/{}", enc(id));
    if let Some(c) = &opts.confirm {
        let carry = format!(
            "<input type=\"hidden\" name=\"decision\" value=\"{}\">{}{}",
            c.decision,
            c.body.as_ref().map_or(String::new(), |b| format!(
                "<textarea name=\"body\" hidden>{}</textarea>",
                esc_text(b)
            )),
            c.rel_path.as_ref().map_or(String::new(), |r| format!(
                "<input type=\"hidden\" name=\"rel_path\" value=\"{}\">",
                esc(r)
            ))
        );
        return format!(
            "<form class=\"decide confirm\" method=\"post\" action=\"{action}\">\n{sig}<p class=\"warn\">This changes the protected note <code>{rel}</code>. To go ahead, type its path.</p>\n{carry}\n<p class=\"row\"><label for=\"confirm\">Path of the protected note</label> <input id=\"confirm\" name=\"confirm\" type=\"text\" autocomplete=\"off\" required> <button class=\"btn primary\" type=\"submit\">Approve anyway</button> <a class=\"btn\" href=\"{action}\">Cancel</a></p>\n</form>\n",
            rel = esc(&c.rel)
        );
    }
    let mut out = format!(
        "<form class=\"decide\" method=\"post\" action=\"{action}\">\n{sig}<div class=\"acts\">\n"
    );
    if readable {
        out.push_str("<button class=\"btn primary\" type=\"submit\" name=\"decision\" value=\"approve\" data-key=\"a\">Approve <kbd>a</kbd></button>\n");
        out.push_str(&format!("<a class=\"btn\" href=\"{action}?mode=edit#edit-h\" data-key=\"e\">Edit <kbd>e</kbd></a>\n"));
        out.push_str(&format!("<a class=\"btn\" href=\"{action}?mode=merge#merge-h\" data-key=\"m\">Merge into <kbd>m</kbd></a>\n"));
    }
    out.push_str("<button class=\"btn\" type=\"submit\" name=\"decision\" value=\"reject\" data-key=\"r\">Reject <kbd>r</kbd></button>\n<button class=\"btn\" type=\"submit\" name=\"decision\" value=\"skip\" data-key=\"s\">Skip <kbd>s</kbd></button>\n<span class=\"keys\"><kbd>j</kbd> <kbd>k</kbd> move, <kbd>?</kbd> help</span>\n</div>\n</form>\n");
    out
}

const HELP: &str = "<section class=\"help\" id=\"help\" aria-label=\"Keys\" hidden>\n<h2>Keys</h2>\n<dl><dt><kbd>j</kbd> <kbd>k</kbd></dt><dd>next, previous proposal</dd><dt><kbd>a</kbd></dt><dd>approve</dd><dt><kbd>e</kbd></dt><dd>edit the text, then approve</dd><dt><kbd>m</kbd></dt><dd>merge into another note</dd><dt><kbd>r</kbd></dt><dd>reject</dd><dt><kbd>s</kbd></dt><dd>skip</dd><dt><kbd>?</kbd></dt><dd>show or hide this</dd></dl>\n</section>\n";

/// Where to go after `idx` is dealt with: the next proposal, else the first of the others.
fn next_after(queue: &[Queued], idx: usize, wrap: bool) -> Option<String> {
    queue
        .get(idx + 1)
        .or_else(|| {
            if wrap {
                queue.first().filter(|_| idx > 0)
            } else {
                None
            }
        })
        .map(|q| q.id().to_string())
}

fn go(state: &State, to: Option<String>, flash: Flash) -> Reply {
    let n = state.put_flash(flash);
    match to {
        Some(id) => Reply::redirect(&format!("/review/{}?done={n}", enc(&id))),
        None => Reply::redirect(&format!("/?done={n}")),
    }
}

enum Outcome {
    Done(Applied),
    /// The note that is protected and was not confirmed.
    Protected(String),
    Failed(anyhow::Error),
}

/// Applies `decision` through the review code. A protected note is forced only when `confirm`
/// is exactly its path.
fn run(brain: &Brain, id: &str, decision: &Decision, confirm: Option<&str>) -> Outcome {
    match review::apply(brain, id, decision.clone()) {
        Ok(a) => Outcome::Done(a),
        Err(e) => match e.downcast_ref::<Protected>() {
            Some(Protected(rel)) if confirm == Some(rel.as_str()) => {
                match review::apply(brain, id, review::forced(decision.clone())) {
                    Ok(a) => Outcome::Done(a),
                    Err(e) => Outcome::Failed(e),
                }
            }
            Some(Protected(rel)) => Outcome::Protected(rel.clone()),
            None => Outcome::Failed(e),
        },
    }
}

/// `POST /review/<id>`: one decision.
pub fn post(state: &State, request: &mut tiny_http::Request, id: &str) -> Reply {
    let form = match super::read_form(state, request) {
        Ok(f) => f,
        Err(refusal) => return refusal,
    };
    let brain = &state.brain;
    let queue = match data::queue(brain) {
        Ok(q) => q,
        Err(e) => {
            return problem(
                state,
                500,
                "Error",
                &format!("The inbox cannot be read: {e:#}"),
            )
        }
    };
    let Some(idx) = queue.iter().position(|q| q.id() == id) else {
        return gone(state);
    };
    let name = field(&form, "decision").unwrap_or("");
    // The text the owner typed, kept when the decision does not go through.
    let mut kept_body = None;
    let mut kept_path = None;
    let (decision, word): (Decision, &'static str) = match name {
        "skip" => {
            return go(
                state,
                next_after(&queue, idx, false),
                Flash {
                    ok: true,
                    text: format!("skipped {}", review::escape(id)),
                },
            )
        }
        "reject" => (Decision::Reject, "reject"),
        "approve" => (Decision::Approve { force: false }, "approve"),
        "edit" => {
            let body = field(&form, "body").unwrap_or("").replace("\r\n", "\n");
            kept_body = Some(body.clone());
            (Decision::EditThenApprove { body, force: false }, "edit")
        }
        "merge" => {
            let raw = field(&form, "rel_path").unwrap_or("").trim().to_string();
            if raw.is_empty() {
                return Reply::refuse(400, "Refused", "Pick a note to merge into.");
            }
            let rel_path = if raw.ends_with(".md") {
                raw
            } else {
                format!("{raw}.md")
            };
            kept_path = Some(rel_path.clone());
            (
                Decision::MergeInto {
                    rel_path,
                    force: false,
                },
                "merge",
            )
        }
        _ => return Reply::refuse(400, "Refused", "Unknown decision."),
    };
    let confirm = field(&form, "confirm").map(|c| c.trim().to_string());
    match run(brain, id, &decision, confirm.as_deref()) {
        Outcome::Done(applied) => {
            let mut text = decision.done_line(id, &applied);
            if let Some(w) = &applied.warning {
                text.push_str(&format!(" ({w})"));
            }
            go(
                state,
                next_after(&queue, idx, true),
                Flash { ok: true, text },
            )
        }
        Outcome::Protected(rel) => {
            let confirm = Confirm {
                decision: match word {
                    "approve" => "approve",
                    "edit" => "edit",
                    _ => "merge",
                },
                rel,
                body: kept_body.clone(),
                rel_path: kept_path.clone(),
            };
            let error = confirm_error(confirm_given(&confirm.rel, field(&form, "confirm")));
            render(
                state,
                id,
                Opts {
                    error,
                    confirm: Some(confirm),
                    ..Opts::plain()
                },
                200,
            )
        }
        Outcome::Failed(e) => {
            let text = format!("{e:#}");
            if e.is::<Incomplete>() {
                return problem(
                    state,
                    500,
                    "Done only in part",
                    &format!("{text}. Check the brain with git status before going on."),
                );
            }
            let mode = match word {
                "edit" => Mode::Edit(kept_body),
                "merge" => Mode::Merge,
                _ => Mode::Plain,
            };
            render(
                state,
                id,
                Opts {
                    mode,
                    error: Some(format!("Not done: {text}")),
                    ..Opts::plain()
                },
                422,
            )
        }
    }
}

/// Whether a wrong confirmation was typed (as opposed to none yet).
fn confirm_given(rel: &str, typed: Option<&str>) -> Option<String> {
    typed
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != rel)
        .map(String::from)
}

fn confirm_error(wrong: Option<String>) -> Option<String> {
    wrong.map(|_| "That is not the path of the protected note. Nothing was changed.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_confirmation_is_reported_and_none_is_not() {
        assert!(confirm_error(confirm_given("a/b.md", Some("a/c.md"))).is_some());
        assert!(confirm_error(confirm_given("a/b.md", None)).is_none());
        assert!(confirm_error(confirm_given("a/b.md", Some("  "))).is_none());
    }

    #[test]
    fn the_next_proposal_wraps_only_when_asked() {
        let q: Vec<Queued> = ["a", "b", "c"]
            .iter()
            .map(|i| Queued::Unreadable {
                id: (*i).into(),
                reason: String::new(),
            })
            .collect();
        assert_eq!(next_after(&q, 0, false).as_deref(), Some("b"));
        assert_eq!(next_after(&q, 2, false), None);
        assert_eq!(next_after(&q, 2, true).as_deref(), Some("a"));
        assert_eq!(next_after(&q[..1], 0, true), None);
    }
}
