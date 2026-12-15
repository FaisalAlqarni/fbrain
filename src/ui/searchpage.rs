//! The search screen: the CLI's search (the resident model process, else keywords), with its
//! history and as-of options, scores shown and private notes marked.

use super::data;
use super::html::esc;
use super::md::note_href;
use super::views::{self, Screen};
use super::{field, Reply, State};
use crate::note::Status;
use crate::search::Filter;

const STATUSES: [(&str, Status); 5] = [
    ("active", Status::Active),
    ("done", Status::Done),
    ("stale", Status::Stale),
    ("superseded", Status::Superseded),
    ("invalidated", Status::Invalidated),
];

/// `YYYY-MM-DD` with a real-looking month and day.
fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        && matches!(s[5..7].parse::<u8>(), Ok(1..=12))
        && matches!(s[8..].parse::<u8>(), Ok(1..=31))
}

/// `GET /search?q=&history=1&as_of=&status=`
pub fn show(state: &State, query: &[(String, String)]) -> Reply {
    let q = field(query, "q").unwrap_or("").trim();
    let history = field(query, "history").is_some();
    let as_of = field(query, "as_of").unwrap_or("").trim();
    let status = field(query, "status").unwrap_or("");
    let mut out = views::heading("Search");
    out.push_str(&format!(
        "<form class=\"find searchform\" method=\"get\" action=\"/search\" role=\"search\">\n<label class=\"sr\" for=\"q\">Search the notes</label>\n<input id=\"q\" name=\"q\" type=\"search\" value=\"{}\" autocomplete=\"off\" placeholder=\"Words from a note\">\n<button class=\"btn\" type=\"submit\">Search</button>\n<details class=\"opts\"{}><summary>Options</summary>\n<p class=\"row\"><label><input type=\"checkbox\" name=\"history\" value=\"1\"{}> Include superseded, invalidated and expired notes</label></p>\n<p class=\"row\"><label for=\"as_of\">As of</label> <input id=\"as_of\" name=\"as_of\" type=\"text\" value=\"{}\" placeholder=\"YYYY-MM-DD\" size=\"12\"> <label for=\"status\">Status</label> <select id=\"status\" name=\"status\"><option value=\"\">any</option>{}</select></p>\n</details>\n</form>\n",
        esc(q),
        if history || !as_of.is_empty() || !status.is_empty() { " open" } else { "" },
        if history { " checked" } else { "" },
        esc(as_of),
        STATUSES
            .iter()
            .map(|(n, _)| format!(
                "<option value=\"{n}\"{}>{n}</option>",
                if *n == status { " selected" } else { "" }
            ))
            .collect::<String>()
    ));
    if q.is_empty() {
        out.push_str("<p class=\"plain\">Type words from a note. Searching reads the same index as <code>fbrain search</code>.</p>");
        return page(state, &out);
    }
    if !as_of.is_empty() && !is_date(as_of) {
        out.push_str("<p class=\"alert\" role=\"alert\">As of needs a date like 2026-12-15.</p>");
        return page(state, &out);
    }
    let filter = Filter {
        history,
        as_of: (!as_of.is_empty()).then(|| as_of.to_string()),
        statuses: STATUSES
            .iter()
            .find(|(n, _)| *n == status)
            .map(|(_, s)| vec![*s]),
    };
    match data::search_with(&state.brain, &state.cache_dir, q, filter) {
        Err(e) => out.push_str(&format!(
            "<p class=\"alert\" role=\"alert\">The search failed: {}</p>",
            esc(&format!("{e:#}"))
        )),
        Ok(r) => {
            if let Some(why) = &r.off {
                out.push_str(&format!(
                    "<p class=\"notice\">Meaning-based search is off ({}). These are keyword matches.</p>\n",
                    esc(why)
                ));
            }
            if r.found.is_empty() {
                out.push_str("<p class=\"plain\">No notes match.</p>");
            } else {
                out.push_str(&format!(
                    "<p class=\"sub\">{} {}</p>\n<ol class=\"hits\">\n",
                    r.found.len(),
                    if r.found.len() == 1 {
                        "match"
                    } else {
                        "matches"
                    }
                ));
                for f in &r.found {
                    let status = format!("{:?}", f.status).to_lowercase();
                    out.push_str(&format!(
                        "<li><div class=\"hit-head\"><a href=\"{}\"><b>{}</b></a> <span class=\"score\">score {:.2}</span>{}{}</div><p class=\"path\"><code>{}</code>{}</p><p class=\"snip\">{}</p></li>\n",
                        note_href(&f.rel_path),
                        esc(&f.title),
                        f.score,
                        if status == "active" { String::new() } else { format!(" <span class=\"st {status}\">{status}</span>") },
                        if f.private { " <span class=\"tag private\">private</span>" } else { "" },
                        esc(&f.rel_path),
                        if f.heading.is_empty() { String::new() } else { format!(" <span class=\"sub\">under {}</span>", esc(&f.heading)) },
                        esc(&super::md::plain_snippet(&f.snippet, &f.title))
                    ));
                }
                out.push_str("</ol>");
            }
        }
    }
    page(state, &out)
}

fn page(state: &State, body: &str) -> Reply {
    Reply::html(
        200,
        views::frame(Screen::Search, "Search", &state.ctx(), "wide", "", body),
    )
}

#[cfg(test)]
mod tests {
    use super::is_date;

    #[test]
    fn dates_are_checked_for_shape() {
        assert!(is_date("2026-12-15"));
        for bad in [
            "",
            "2026-13-01",
            "2026-12-32",
            "26-12-15",
            "2026/12/15",
            "2026-12-1x",
            "today",
        ] {
            assert!(!is_date(bad), "{bad}");
        }
    }
}
