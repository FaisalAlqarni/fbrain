//! The stats screen: what was decided and by whom, how long proposals wait, and the state of the
//! notes. Everything comes from the brain's git history, the inbox and the notes themselves; the
//! charts are inline SVG drawn here, with the numbers beside them.

use super::data::{self, Queued};
use super::html::esc;
use super::md::note_href;
use super::notes;
use super::views::{self, Screen};
use super::Reply;
use super::State;
use crate::brain::Brain;
use crate::note::{split_frontmatter, Note};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The kinds a decision has, in the order the charts stack them.
const KINDS: [&str; 5] = ["add", "update", "supersede", "invalidate", "merge"];
const DAYS: i64 = 14;
/// How many commits are read, and how many of them are looked into for their proposer.
const MAX_COMMITS: usize = 3000;
const MAX_LOOKUPS: usize = 400;

/// One decision fbrain recorded in git.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub id: String,
    /// `add`, `update`, `supersede`, `invalidate`, `merge` or `reject`.
    pub verb: String,
    pub at: i64,
    pub auto: bool,
    pub proposer: String,
    /// Seconds from the proposal's id to the decision.
    pub waited: Option<i64>,
}

pub struct Pending {
    pub op: String,
    pub proposer: String,
    pub age: Option<i64>,
}

pub struct Stats {
    pub decisions: Vec<Decision>,
    pub undone: usize,
    pub pending: Vec<Pending>,
    /// Whether git history was available.
    pub git: bool,
}

/// `fbrain: <verb> <label> (<id>)` as `(verb, id)`; `None` for other commits.
fn parse_subject(subject: &str) -> Option<(&str, &str)> {
    let head = subject.strip_prefix("fbrain: ")?.strip_suffix(')')?;
    let (head, id) = head.rsplit_once(" (")?;
    let verb = head.split_once(' ').map_or(head, |(v, _)| v);
    matches!(
        verb,
        "add" | "update" | "supersede" | "invalidate" | "merge" | "reject"
    )
    .then_some((verb, id))
}

fn trailer<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    body.lines()
        .find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix(": ")))
}

/// The proposer a decision's note or proposal file names.
fn proposer_of(brain: &Brain, sha: &str, verb: &str, id: &str, label: &str) -> String {
    let at = |rev: String| brain.git_run(&["show", &rev], &[]).ok();
    if verb != "reject" {
        if let Some(text) = at(format!("{sha}:{label}")) {
            if let Some(p) = Note::parse(label, &text).fm.proposed_by {
                return p;
            }
        }
    }
    // The proposal file as it was before the decision, when it was in git.
    if let Some(text) = at(format!("{sha}~1:inbox/{id}.md")) {
        let (yaml, _) = split_frontmatter(&text);
        if let Some(Ok(serde_norway::Value::Mapping(m))) =
            yaml.map(|y| serde_norway::from_str::<serde_norway::Value>(&y))
        {
            if let Some(p) = m.get("proposed_by").and_then(|v| v.as_str()) {
                return p.to_string();
            }
        }
    }
    "unknown".to_string()
}

pub fn gather(brain: &Brain) -> Stats {
    let now = data::now_secs();
    let mut decisions = Vec::new();
    let mut undone = HashSet::new();
    let git = matches!(brain.git_unavailable(), Ok(None));
    if git {
        let log = brain
            .git_run(
                &[
                    "log",
                    "-n",
                    &MAX_COMMITS.to_string(),
                    "--format=%H%x1f%ct%x1f%B%x1e",
                    "--grep=^fbrain: ",
                    "--grep=^undo ",
                ],
                &[],
            )
            .unwrap_or_default();
        let mut lookups = 0;
        for rec in log.split('\x1e') {
            let mut f = rec.trim_start_matches('\n').splitn(3, '\x1f');
            let (Some(sha), Some(at), Some(msg)) = (f.next(), f.next(), f.next()) else {
                continue;
            };
            let Ok(at) = at.parse::<i64>() else { continue };
            let subject = msg.lines().next().unwrap_or("");
            if let Some(id) = subject.strip_prefix("undo ") {
                if trailer(msg, "fbrain-undo").is_some() {
                    undone.insert(id.to_string());
                }
                continue;
            }
            let Some((verb, id)) = parse_subject(subject) else {
                continue;
            };
            let label = subject
                .strip_prefix("fbrain: ")
                .and_then(|s| s.strip_suffix(')'))
                .and_then(|s| s.rsplit_once(" ("))
                .and_then(|(h, _)| h.split_once(' '))
                .map_or("", |(_, l)| l);
            let auto = trailer(msg, "fbrain-auto").is_some();
            let proposer = match trailer(msg, "fbrain-proposer") {
                Some(p) => p.to_string(),
                None if lookups < MAX_LOOKUPS => {
                    lookups += 1;
                    proposer_of(brain, sha, verb, id, label)
                }
                None => "unknown".to_string(),
            };
            decisions.push(Decision {
                id: id.to_string(),
                verb: verb.to_string(),
                at,
                auto,
                proposer,
                waited: data::stamp_of(id).map(|t| (at - t).max(0)),
            });
        }
    }
    // An auto-approval that was undone is not a decision any more: it is waiting again.
    decisions.retain(|d| !(d.auto && undone.contains(&d.id)));
    let pending = data::queue(brain)
        .unwrap_or_default()
        .iter()
        .map(|q| match q {
            Queued::Ready(p) => Pending {
                op: super::inbox::op_word(p.input.op).to_string(),
                proposer: p.input.proposed_by.clone(),
                age: data::proposed_at(brain, &p.id).map(|t| (now - t).max(0)),
            },
            Queued::Unreadable { id, .. } => Pending {
                op: "unreadable".to_string(),
                proposer: "unknown".to_string(),
                age: data::proposed_at(brain, id).map(|t| (now - t).max(0)),
            },
        })
        .collect();
    Stats {
        decisions,
        undone: undone.len(),
        pending,
        git,
    }
}

pub fn median(v: &mut [i64]) -> Option<i64> {
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    Some(v[v.len() / 2])
}

fn span(secs: i64) -> String {
    match secs {
        s if s < 60 => "under a minute".to_string(),
        s if s < 3600 => format!("{} min", s / 60),
        s if s < 86400 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86400),
    }
}

fn pct(n: usize, of: usize) -> String {
    if of == 0 {
        "-".to_string()
    } else {
        format!("{}%", (n * 100 + of / 2) / of)
    }
}

/// Decisions of the last `DAYS` days, stacked by kind: `[(day number, counts per kind)]`, oldest
/// first, the last entry being today.
pub fn per_day(decisions: &[Decision], today: i64) -> Vec<(i64, [usize; 5])> {
    let mut days: Vec<(i64, [usize; 5])> = (0..DAYS)
        .map(|i| (today - (DAYS - 1 - i), [0; 5]))
        .collect();
    for d in decisions {
        let day = d.at.div_euclid(86400);
        if let (Some(slot), Some(k)) = (
            days.iter_mut().find(|(n, _)| *n == day),
            KINDS.iter().position(|k| *k == d.verb),
        ) {
            slot.1[k] += 1;
        }
    }
    days
}

/// The stacked bar chart, with the number of each day over its bar.
fn day_chart(days: &[(i64, [usize; 5])]) -> String {
    let max = days
        .iter()
        .map(|(_, c)| c.iter().sum::<usize>())
        .max()
        .unwrap_or(0)
        .max(1);
    let (w, h, base, top) = (14 * 40 + 20, 170, 140, 22);
    let scale = (base - top) as f64 / max as f64;
    let mut out = format!(
        "<svg class=\"chart\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\" role=\"img\" aria-label=\"Decisions per day for the last {DAYS} days, by kind\">\n<line class=\"axis\" x1=\"10\" y1=\"{base}\" x2=\"{}\" y2=\"{base}\"/>\n",
        w - 10
    );
    for (i, (day, counts)) in days.iter().enumerate() {
        let x = 20 + i * 40;
        let mut y = base as f64;
        let total: usize = counts.iter().sum();
        for (k, n) in counts.iter().enumerate() {
            if *n == 0 {
                continue;
            }
            let hh = *n as f64 * scale;
            y -= hh;
            out.push_str(&format!(
                "<rect class=\"bar {}\" x=\"{x}\" y=\"{y:.1}\" width=\"28\" height=\"{hh:.1}\"><title>{} {}: {n}</title></rect>\n",
                kind_class(k),
                data::utc_date(day * 86400),
                KINDS[k]
            ));
        }
        if total > 0 {
            out.push_str(&format!(
                "<text class=\"val\" x=\"{}\" y=\"{:.1}\" text-anchor=\"middle\">{total}</text>\n",
                x + 14,
                y - 4.0
            ));
        }
        let label = data::utc_date(day * 86400);
        out.push_str(&format!(
            "<text class=\"lab\" x=\"{}\" y=\"{}\" text-anchor=\"middle\">{}</text>\n",
            x + 14,
            base + 16,
            &label[8..]
        ));
    }
    out.push_str("</svg>\n");
    out
}

/// The unit class names of `KINDS` as chart classes (`bar add`, ...): index 4 is `merge`.
fn kind_class(i: usize) -> &'static str {
    KINDS[i]
}

fn bar_row(label: &str, n: usize, max: usize, class: &str) -> String {
    let w = if max == 0 {
        0.0
    } else {
        n as f64 * 100.0 / max as f64
    };
    format!(
        "<tr><th scope=\"row\">{label}</th><td class=\"barcell\"><svg class=\"hbar\" viewBox=\"0 0 100 10\" width=\"100%\" height=\"10\" preserveAspectRatio=\"none\" aria-hidden=\"true\"><rect class=\"bar {class}\" x=\"0\" y=\"0\" width=\"{w:.1}\" height=\"10\"/></svg></td><td class=\"num\">{n}</td></tr>\n"
    )
}

fn table_of(rows: &[(String, usize, &str)]) -> String {
    let max = rows.iter().map(|r| r.1).max().unwrap_or(0);
    let mut out = String::from("<table class=\"bars\">\n<tbody>\n");
    for (label, n, class) in rows {
        out.push_str(&bar_row(label, *n, max, class));
    }
    out.push_str("</tbody>\n</table>\n");
    out
}

fn stalest(brain: &Brain, items: &[notes::Item]) -> Vec<(String, i64)> {
    let mut last: HashMap<String, i64> = HashMap::new();
    let in_git = matches!(brain.git_unavailable(), Ok(None));
    if in_git {
        if let Ok(log) = brain.git_run(
            &["log", "--format=@%ct", "--name-only", "--no-renames"],
            &[],
        ) {
            let mut at = 0;
            for l in log.lines() {
                if let Some(t) = l.strip_prefix('@') {
                    at = t.parse().unwrap_or(0);
                } else if !l.is_empty() {
                    last.entry(l.to_string()).or_insert(at);
                }
            }
        }
    }
    let mtimes: HashMap<String, i64> = brain
        .notes()
        .unwrap_or_default()
        .into_iter()
        .map(|r| (r.rel_path, (r.mtime_ns / 1_000_000_000) as i64))
        .collect();
    let mut all: Vec<(String, i64)> = items
        .iter()
        .map(|i| {
            let rel = &i.note.rel_path;
            let t = last
                .get(rel)
                .or_else(|| mtimes.get(rel))
                .copied()
                .unwrap_or(0);
            (rel.clone(), t)
        })
        .collect();
    all.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    all.truncate(5);
    all
}

pub fn show(state: &State) -> Reply {
    let brain = &state.brain;
    let s = gather(brain);
    let now = data::now_secs();
    let today = now.div_euclid(86400);
    let mut out = views::heading("Stats");
    if !s.git {
        out.push_str("<p class=\"warn\">This brain is not in git, so there is no history to count. Only the inbox and the notes are shown.</p>\n");
    }

    // Decisions.
    let approved = s
        .decisions
        .iter()
        .filter(|d| !d.auto && d.verb != "reject")
        .count();
    let auto = s.decisions.iter().filter(|d| d.auto).count();
    let rejected = s.decisions.iter().filter(|d| d.verb == "reject").count();
    let decided = approved + auto + rejected;
    out.push_str("<section aria-labelledby=\"dec-h\">\n<h2 id=\"dec-h\">Decisions</h2>\n");
    let days = per_day(&s.decisions, today);
    out.push_str(&day_chart(&days));
    out.push_str("<ul class=\"legend\">\n");
    for (i, k) in KINDS.iter().enumerate() {
        let n: usize = days.iter().map(|(_, c)| c[i]).sum();
        out.push_str(&format!(
            "<li><span class=\"sw {}\" aria-hidden=\"true\"></span>{k} <b>{n}</b></li>\n",
            kind_class(i)
        ));
    }
    out.push_str(&format!("</ul>\n<p class=\"sub\">The last {DAYS} days, UTC. Rejections are not drawn: they make no commit unless the proposal was committed first.</p>\n"));
    out.push_str(&format!(
        "<table class=\"facts-table\">\n<tbody>\n<tr><th scope=\"row\">Approved by you</th><td>{approved}</td><td>{}</td></tr>\n<tr><th scope=\"row\">Approved automatically</th><td>{auto}</td><td>{}</td></tr>\n<tr><th scope=\"row\">Rejected</th><td>{rejected}</td><td>{}</td></tr>\n<tr><th scope=\"row\">Auto-approvals undone</th><td>{}</td><td></td></tr>\n</tbody>\n</table>\n<p class=\"sub\">Shares are of the {decided} decisions in the history.</p>\n</section>\n",
        pct(approved, decided),
        pct(auto, decided),
        pct(rejected, decided),
        s.undone
    ));

    // By proposer.
    let mut by: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for d in &s.decisions {
        by.entry(d.proposer.clone()).or_default().0 += 1;
    }
    for p in &s.pending {
        by.entry(p.proposer.clone()).or_default().1 += 1;
    }
    let mut rows: Vec<(String, usize, usize)> =
        by.into_iter().map(|(k, (d, w))| (k, d, w)).collect();
    rows.sort_by(|a, b| (b.1 + b.2).cmp(&(a.1 + a.2)).then(a.0.cmp(&b.0)));
    out.push_str("<section aria-labelledby=\"prop-h\">\n<h2 id=\"prop-h\">By proposer</h2>\n");
    if rows.is_empty() {
        out.push_str("<p class=\"plain\">No proposals yet.</p>\n");
    } else {
        let mut t: Vec<(String, usize, &str)> = Vec::new();
        for (name, d, w) in rows.iter().take(8) {
            t.push((
                format!(
                    "{} <span class=\"sub\">{d} decided, {w} waiting</span>",
                    esc(name)
                ),
                d + w,
                "update",
            ));
        }
        out.push_str(&table_of(&t));
    }
    out.push_str("</section>\n");

    // Waiting.
    let mut waited: Vec<i64> = s.decisions.iter().filter_map(|d| d.waited).collect();
    let mut ages: Vec<i64> = s.pending.iter().filter_map(|p| p.age).collect();
    let longest = waited.iter().copied().max();
    let oldest = ages.iter().copied().max();
    let kinds_waiting = {
        let mut m: BTreeMap<&str, usize> = BTreeMap::new();
        for p in &s.pending {
            *m.entry(p.op.as_str()).or_default() += 1;
        }
        m
    };
    out.push_str(&format!(
        "<section aria-labelledby=\"wait-h\">\n<h2 id=\"wait-h\">Time in the inbox</h2>\n<table class=\"facts-table\">\n<tbody>\n<tr><th scope=\"row\">Waiting now</th><td>{}</td><td>{}</td></tr>\n<tr><th scope=\"row\">Oldest waiting</th><td>{}</td><td></td></tr>\n<tr><th scope=\"row\">Median wait before a decision</th><td>{}</td><td></td></tr>\n<tr><th scope=\"row\">Longest wait before a decision</th><td>{}</td><td></td></tr>\n</tbody>\n</table>\n",
        s.pending.len(),
        esc(&median(&mut ages).map_or("-".to_string(), |m| format!("median age {}", span(m)))),
        esc(&oldest.map_or("-".to_string(), span)),
        esc(&median(&mut waited).map_or("-".to_string(), span)),
        esc(&longest.map_or("-".to_string(), span)),
    ));
    if !kinds_waiting.is_empty() {
        let t: Vec<(String, usize, &str)> = kinds_waiting
            .iter()
            .map(|(k, n)| ((*k).to_string(), *n, *k))
            .collect();
        out.push_str("<h3>Waiting, by kind</h3>\n");
        out.push_str(&table_of(&t));
    }
    out.push_str("</section>\n");

    // Notes.
    let items = notes::load(brain).unwrap_or_default();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for it in &items {
        *counts.entry(it.status).or_default() += 1;
    }
    out.push_str(&format!(
        "<section aria-labelledby=\"notes-h\">\n<h2 id=\"notes-h\">Notes <span class=\"n\">{}</span></h2>\n",
        items.len()
    ));
    let order = [
        "active",
        "done",
        "stale",
        "superseded",
        "invalidated",
        "expired",
    ];
    let rows: Vec<(String, usize, &str)> = order
        .iter()
        .filter_map(|k| {
            counts
                .get(k)
                .map(|n| (format!("<a href=\"/notes?status={k}\">{k}</a>"), *n, *k))
        })
        .collect();
    out.push_str(&table_of(&rows));
    let mut big: Vec<&notes::Item> = items.iter().collect();
    big.sort_by(|a, b| {
        b.size
            .cmp(&a.size)
            .then(a.note.rel_path.cmp(&b.note.rel_path))
    });
    out.push_str("<div class=\"two\"><div><h3>Largest</h3>\n<ol class=\"top\">\n");
    for it in big.iter().take(5) {
        out.push_str(&format!(
            "<li><a href=\"{}\"><code>{}</code></a> <span class=\"sub\">{} KB</span></li>\n",
            note_href(&it.note.rel_path),
            esc(&it.note.rel_path),
            format_args!("{:.1}", it.size as f64 / 1024.0)
        ));
    }
    out.push_str("</ol></div>\n<div><h3>Stalest</h3>\n<ol class=\"top\">\n");
    for (rel, t) in stalest(brain, &items) {
        out.push_str(&format!(
            "<li><a href=\"{}\"><code>{}</code></a> <span class=\"sub\">changed {}, {} ago</span></li>\n",
            note_href(&rel),
            esc(&rel),
            data::utc_date(t),
            span((now - t).max(0))
        ));
    }
    out.push_str("</ol></div></div>\n</section>\n");

    Reply::html(
        200,
        views::frame(Screen::Stats, "Stats", &state.ctx(), "wide", "", &out),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subjects_are_read_for_every_decision_and_nothing_else() {
        assert_eq!(
            parse_subject("fbrain: add a/b.md (20261201T000000Z-x)"),
            Some(("add", "20261201T000000Z-x"))
        );
        assert_eq!(
            parse_subject("fbrain: merge a.md (id)"),
            Some(("merge", "id"))
        );
        assert_eq!(
            parse_subject("fbrain: reject a.md (id)"),
            Some(("reject", "id"))
        );
        for other in [
            "fbrain: propose id",
            "fbrain: lint --fix (L008)",
            "undo id",
            "init",
            "fbrain: add",
        ] {
            assert_eq!(parse_subject(other), None, "{other}");
        }
    }

    #[test]
    fn the_median_is_the_middle_value() {
        assert_eq!(median(&mut []), None);
        assert_eq!(median(&mut [5]), Some(5));
        assert_eq!(median(&mut [9, 1, 5]), Some(5));
        assert_eq!(median(&mut [1, 2, 3, 100]), Some(3));
    }

    #[test]
    fn days_are_counted_by_kind_and_old_ones_fall_off() {
        let at = |day: i64| day * 86400 + 100;
        let d = |verb: &str, day: i64| Decision {
            id: "x".into(),
            verb: verb.into(),
            at: at(day),
            auto: false,
            proposer: "p".into(),
            waited: None,
        };
        let list = [
            d("add", 100),
            d("add", 100),
            d("update", 99),
            d("merge", 100),
            d("reject", 100),
            d("add", 50),
        ];
        let days = per_day(&list, 100);
        assert_eq!(days.len(), 14);
        assert_eq!(days[13], (100, [2, 0, 0, 0, 1]));
        assert_eq!(days[12], (99, [0, 1, 0, 0, 0]));
        assert_eq!(
            days.iter()
                .map(|(_, c)| c.iter().sum::<usize>())
                .sum::<usize>(),
            4
        );
    }

    #[test]
    fn the_chart_has_a_bar_per_count_and_no_style_attribute() {
        let days = per_day(
            &[Decision {
                id: "x".into(),
                verb: "add".into(),
                at: 100 * 86400,
                auto: false,
                proposer: "p".into(),
                waited: None,
            }],
            100,
        );
        let svg = day_chart(&days);
        assert!(
            svg.contains("class=\"bar add\"") && svg.contains("<title>1970-04-11 add: 1</title>"),
            "{svg}"
        );
        assert!(!svg.contains("style=") && !svg.contains("<script"));
        assert!(svg.contains("role=\"img\""));
        // An empty chart still draws its axis.
        assert!(day_chart(&per_day(&[], 100)).contains("class=\"axis\""));
    }

    #[test]
    fn shares_round_and_an_empty_total_is_a_dash() {
        assert_eq!(pct(1, 3), "33%");
        assert_eq!(pct(2, 3), "67%");
        assert_eq!(pct(0, 0), "-");
    }
}
