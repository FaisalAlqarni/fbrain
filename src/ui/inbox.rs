//! The inbox: one fixed-column row per pending proposal. State restyles a row; it never moves it.

use super::data::{self, Queued};
use super::html::{enc, esc};
use crate::auto;
use crate::brain::Brain;
use crate::proposals::Op;

/// What the list shows of one inbox file.
pub struct Item {
    pub id: String,
    /// `None` for a file that is not a proposal.
    pub op: Option<Op>,
    pub target: String,
    pub title: String,
    pub by: String,
    /// Seconds since it was written.
    pub age: Option<i64>,
    /// The highest similarity to an existing note.
    pub top: Option<f32>,
    pub private: bool,
    pub protected: bool,
    /// Why the file cannot be read as a proposal.
    pub unreadable: Option<String>,
}

pub fn op_word(op: Op) -> &'static str {
    match op {
        Op::Add => "add",
        Op::Update => "update",
        Op::Supersede => "supersede",
        Op::Invalidate => "invalidate",
    }
}

fn item(brain: &Brain, q: &Queued) -> Item {
    let now = data::now_secs();
    let age = |id: &str| data::proposed_at(brain, id).map(|t| (now - t).max(0));
    match q {
        Queued::Ready(p) => Item {
            id: p.id.clone(),
            op: Some(p.input.op),
            target: p.input.target.clone(),
            title: data::title_of(brain, p),
            by: p.input.proposed_by.clone(),
            age: age(&p.id),
            top: p.conflicts.iter().map(|c| c.score).reduce(f32::max),
            private: data::touches_private(brain, p),
            protected: data::target_note(brain, p).is_some_and(|n| n.is_protected()),
            unreadable: None,
        },
        Queued::Unreadable { id, reason } => Item {
            id: id.clone(),
            op: None,
            target: format!("inbox/{id}.md"),
            title: "Unreadable proposal".to_string(),
            by: String::new(),
            age: age(id),
            top: None,
            private: false,
            protected: false,
            unreadable: Some(reason.clone()),
        },
    }
}

/// The kind chip: one fixed colour per kind, on every screen, and always the word as well.
pub fn kind_chip(op: Option<Op>) -> String {
    match op {
        Some(op) => format!("<span class=\"op {w}\">{w}</span>", w = op_word(op)),
        None => "<span class=\"op bad\">unreadable</span>".to_string(),
    }
}

/// A file name that can be opened as a page: the review page needs a bare, printable id.
fn openable(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && !id.contains(['/', '\\', ':'])
        && !id.chars().any(char::is_control)
}

fn row(it: &Item, strong: f32) -> String {
    let mut class = String::from("qrow");
    if it.unreadable.is_some() {
        class.push_str(" bad");
    }
    if it.protected {
        class.push_str(" prot");
    }
    let by = if it.by.is_empty() { "?" } else { &it.by };
    let age = it.age.map_or("?".to_string(), data::age_text);
    let score = it
        .top
        .map_or("<span class=\"none\">none</span>".to_string(), |s| {
            format!("{s:.2}")
        });
    let chip = match it.top {
        Some(s) if s >= strong => "<span class=\"tag strong\">strong</span>",
        _ => "",
    };
    let sub = match &it.unreadable {
        Some(why) => format!("<span class=\"why\">{}</span>", esc(why)),
        None => format!("<code>{}</code>", esc(&it.target)),
    };
    let mut marks = String::new();
    if it.private {
        marks.push_str(" <span class=\"tag private\">private</span>");
    }
    if it.protected {
        marks.push_str(" <span class=\"tag prot\">protected</span>");
    }
    let what = format!(
        "<span class=\"c-what\"><span class=\"t\"><b>{}</b>{marks}</span>{sub}</span>",
        esc(&it.title)
    );
    let cells = format!(
        "<span class=\"c-kind\">{}</span>{what}<span class=\"c-by\">{}</span><span class=\"c-age\">{}</span><span class=\"c-score\">{score}</span><span class=\"c-mark\">{chip}</span>",
        kind_chip(it.op),
        esc(by),
        esc(&age)
    );
    if openable(&it.id) {
        format!(
            "<li><a class=\"{class}\" href=\"/review/{}\">{cells}</a></li>\n",
            enc(&it.id)
        )
    } else {
        // The file name cannot go in an address: it is shown, and has to be dealt with by hand.
        format!("<li><div class=\"{class}\">{cells}</div></li>\n")
    }
}

/// The line that leads to the digest.
fn auto_line(brain: &Brain) -> String {
    let Ok(list) = auto::digest(brain) else {
        return String::new();
    };
    let new = list.iter().filter(|e| e.new).count();
    if new > 0 {
        format!(
            "<p class=\"autoline\"><span class=\"carbon-dot\" aria-hidden=\"true\"></span><a href=\"/auto\">{new} auto-approved since you last looked</a></p>\n"
        )
    } else if !list.is_empty() {
        format!(
            "<p class=\"autoline\"><span class=\"carbon-dot\" aria-hidden=\"true\"></span><a href=\"/auto\">{} auto-approved, none new</a></p>\n",
            list.len()
        )
    } else {
        String::new()
    }
}

/// The inbox page's content (after the heading).
pub fn render(brain: &Brain, notice: &str) -> String {
    let queue = match data::queue(brain) {
        Ok(q) => q,
        Err(e) => {
            return format!(
                "<p class=\"alert\">The inbox cannot be read: {}</p>",
                esc(&format!("{e:#}"))
            )
        }
    };
    let strong = data::strong_score(brain);
    let mut out = String::from(notice);
    out.push_str(&auto_line(brain));
    if queue.is_empty() {
        out.push_str(
            "<section class=\"empty\" aria-labelledby=\"empty-h\">\n<h2 id=\"empty-h\">Nothing is waiting</h2>\n<p>Agents send changes to your notes with <code>fbrain propose</code>. Each one waits here until you approve, edit, merge or reject it.</p>\n<p class=\"sub\">Example: <code>fbrain propose --op add --target projects/shop/lessons/cache.md --by claude-code --source session --rationale why</code></p>\n</section>",
        );
        return out;
    }
    out.push_str(&format!(
        "<p class=\"sub\">{} waiting, oldest first</p>\n",
        queue.len()
    ));
    out.push_str("<ul class=\"queue\" role=\"list\" data-queue>\n<li class=\"qhead\" aria-hidden=\"true\"><span class=\"qrow\"><span>Kind</span><span>Note</span><span>From</span><span>Age</span><span>Similar</span><span></span></span></li>\n");
    for q in &queue {
        out.push_str(&row(&item(brain, q), strong));
    }
    out.push_str("</ul>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it(id: &str) -> Item {
        Item {
            id: id.into(),
            op: Some(Op::Update),
            target: "a/<b>.md".into(),
            title: "<script>alert(1)</script>".into(),
            by: "\"x\"".into(),
            age: Some(7200),
            top: Some(0.9),
            private: true,
            protected: false,
            unreadable: None,
        }
    }

    #[test]
    fn a_row_has_every_column_and_escapes_everything() {
        let h = row(&it("20261215T140200Z-x"), 0.75);
        for c in ["c-kind", "c-what", "c-by", "c-age", "c-score", "c-mark"] {
            assert!(h.contains(c), "{c}");
        }
        assert!(h.contains("<span class=\"op update\">update</span>"));
        assert!(h.contains("href=\"/review/20261215T140200Z-x\""));
        assert!(
            h.contains("2 h")
                && h.contains("<span class=\"c-score\">0.90</span>")
                && h.contains("tag strong")
        );
        assert!(h.contains("private"));
        assert!(!h.contains("<script>"), "{h}");
    }

    #[test]
    fn an_unreadable_file_is_marked_and_a_name_that_cannot_be_an_address_has_no_link() {
        let mut i = it("x");
        i.op = None;
        i.unreadable = Some("no proposal frontmatter".into());
        let h = row(&i, 0.75);
        assert!(h.contains("qrow bad") && h.contains("unreadable") && h.contains("no proposal"));
        let h = row(&it("a/b"), 0.75);
        assert!(!h.contains("href=\"/review"));
    }
}
