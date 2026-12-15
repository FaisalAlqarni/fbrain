//! The auto-approved digest: what fbrain approved on its own, as carbon copies, grouped by day,
//! each with its Undo. Undo is `auto::undo`, the code behind `fbrain undo`; its refusals are shown
//! as they are.

use super::data;
use super::decide::notice;
use super::html::esc;
use super::views::{self, Screen};
use super::{field, Flash, Reply, State};
use crate::auto::{self, Entry};
use crate::brain::Brain;

fn days_left(n: i64) -> String {
    if n == 1 {
        "1 day left".to_string()
    } else {
        format!("{n} days left")
    }
}

fn rule_line(rules: &[String]) -> String {
    if rules.is_empty() {
        "Rules passed: none recorded".to_string()
    } else {
        format!("Rules passed: {}", esc(&rules.join(", ")))
    }
}

fn kind(op: &str) -> String {
    let known = ["add", "update"].contains(&op);
    if known {
        format!("<span class=\"op {op}\">{op}</span>")
    } else {
        format!("<span class=\"op bad\">{}</span>", esc(op))
    }
}

fn entry(e: &Entry, title: &str) -> String {
    let model = if e.model == "none" {
        "no model check".to_string()
    } else {
        format!("model said {}", e.model)
    };
    let new = if e.new {
        "<span class=\"tag new\">new</span>"
    } else {
        ""
    };
    let class = if e.new { "carbon new" } else { "carbon" };
    format!(
        "<li class=\"{class}\">\n<div class=\"c-main\"><p class=\"c-title\">{} <b>{}</b> {new}<span class=\"cc\">carbon copy</span></p>\n<p class=\"c-path\"><code>{}</code></p>\n<p class=\"c-rules\">{}</p>\n<p class=\"c-facts\"><span>{}</span><span>from <b>{}</b></span><span>commit <code>{}</code></span><span>at {} UTC</span><span class=\"left\">{}</span></p></div>\n<form method=\"post\" action=\"/auto/undo\"><input type=\"hidden\" name=\"id\" value=\"{}\"><button class=\"btn\" type=\"submit\">Undo</button></form>\n</li>\n",
        kind(&e.op),
        esc(title),
        esc(&e.path),
        rule_line(&e.rules),
        esc(&model),
        esc(if e.proposer.is_empty() { "?" } else { &e.proposer }),
        esc(&e.sha[..e.sha.len().min(7)]),
        data::utc_time(e.committed_at),
        days_left(e.days_left),
        esc(&e.id)
    )
}

/// The page's content after the heading, for the entries newest first.
fn render(brain: &Brain, list: &[Entry], notice_html: &str) -> String {
    let undo_days = crate::config::undo_days(brain);
    let mut out = format!(
        "<p class=\"sub\">fbrain approved these on its own, by your rules. You can undo each one for {undo_days} days.</p>\n{notice_html}"
    );
    if list.is_empty() {
        let enabled = brain
            .config
            .auto_approve
            .as_ref()
            .is_some_and(|a| a.enabled);
        let why = if enabled {
            format!("Nothing has been approved automatically in the last {undo_days} days.")
        } else {
            "Automatic approval is off. To turn it on, set <code>enabled = true</code> under <code>[auto_approve]</code> in <code>.fbrain.toml</code>.".to_string()
        };
        out.push_str(&format!(
            "<section class=\"empty\" aria-labelledby=\"empty-h\">\n<h2 id=\"empty-h\">Nothing to look at</h2>\n<p>{why}</p>\n</section>"
        ));
        return out;
    }
    let new = list.iter().filter(|e| e.new).count();
    if new > 0 {
        out.push_str(&format!(
        "<p class=\"autoline\"><span class=\"carbon-dot\" aria-hidden=\"true\"></span>{} new since you last looked</p>\n",
        new
        ));
    }
    let mut day = String::new();
    let mut open = false;
    for e in list {
        let d = data::utc_date(e.committed_at);
        if d != day {
            if open {
                out.push_str("</ul>\n</section>\n");
            }
            let n = list
                .iter()
                .filter(|x| data::utc_date(x.committed_at) == d)
                .count();
            out.push_str(&format!(
                "<section class=\"day\" aria-label=\"{d}\">\n<h2>{d} <span class=\"sub\">{n} {}</span></h2>\n<ul class=\"carbons\">\n",
                if n == 1 { "change" } else { "changes" }
            ));
            day = d;
            open = true;
        }
        let title =
            data::note(brain, &e.path).map_or_else(|| crate::note::stem(&e.path), |n| n.title);
        out.push_str(&entry(e, &title));
    }
    if open {
        out.push_str("</ul>\n</section>\n");
    }
    out
}

/// `GET /auto`: viewing it counts as a look, as `fbrain inbox` does.
pub fn show(state: &State, query: &[(String, String)]) -> Reply {
    let brain = &state.brain;
    let notice_html = state.flash_of(query).map_or(String::new(), |f| notice(&f));
    let (body, looked) = match auto::digest(brain) {
        Ok(list) => (render(brain, &list, &notice_html), true),
        Err(e) => (
            format!(
                "{notice_html}<p class=\"alert\">The auto-approved changes cannot be read: {}</p>",
                esc(&format!("{e:#}"))
            ),
            false,
        ),
    };
    let reply = Reply::html(
        200,
        views::frame(
            Screen::Auto,
            "Auto-approved",
            &state.ctx(),
            "wide",
            "",
            &format!("{}{body}", views::heading("Auto-approved")),
        ),
    );
    // After the page is built, so this look does not turn its own "new" marks off.
    if looked {
        auto::mark_seen(brain);
    }
    reply
}

/// `POST /auto/undo`: one undo, then back to the digest with what happened.
pub fn undo(state: &State, request: &mut tiny_http::Request) -> Reply {
    let form = match super::read_form(state, request) {
        Ok(f) => f,
        Err(refusal) => return refusal,
    };
    let Some(id) = field(&form, "id").filter(|i| !i.is_empty()) else {
        return Reply::refuse(400, "Refused", "Say which change to undo.");
    };
    let flash = match auto::undo(&state.brain, id) {
        Ok(sha) => Flash {
            ok: true,
            text: format!(
                "undone {} ({}). The proposal is back in the inbox.",
                crate::review::escape(id),
                &sha[..sha.len().min(7)]
            ),
        },
        Err(e) => Flash {
            ok: false,
            text: format!("Not undone: {e:#}"),
        },
    };
    let n = state.put_flash(flash);
    Reply::redirect(&format!("/auto?done={n}"))
}
