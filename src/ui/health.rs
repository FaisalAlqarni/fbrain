//! The health screen: `doctor`'s checks, `lint`'s findings, index age, model status and the
//! installed hooks per harness. The Fix button runs `lint::run` with fixes, the code behind
//! `fbrain lint --fix`, and shows what it changed.

use super::data;
use super::decide::notice;
use super::html::esc;
use super::md::note_href;
use super::views::{self, Screen};
use super::{Flash, Reply, State};
use crate::doctor::{self, Level};
use crate::harness;
use crate::lint;
use std::collections::BTreeMap;

fn level(l: Level) -> (&'static str, &'static str) {
    match l {
        Level::Ok => ("ok", "ok"),
        Level::Warn => ("warn", "warn"),
        Level::Fail => ("fail", "fail"),
    }
}

/// Plain words for a lint rule.
fn rule_name(rule: &str) -> &'static str {
    match rule {
        "L001" => "A link does not resolve",
        "L002" => "A link matches several notes",
        "L003" => "No links to or from the note",
        "L004" => "superseded_by is broken",
        "L005" => "superseded_by points at a retired note",
        "L006" => "A source changed after the note",
        "L007" => "A protected note was changed outside fbrain",
        "L008" => "A retired note has no valid_to",
        "L009" => "The frontmatter does not parse",
        "L010" => "INDEX.md is out of date",
        "L011" => "A link works only through an alias",
        "L012" => "A project has notes but no BRIEF.md",
        "L013" => "A brief may be out of date",
        _ => "Other",
    }
}

fn checks_section(state: &State) -> String {
    let path = state.brain.path.display().to_string();
    let mut out =
        String::from("<section aria-labelledby=\"doc-h\">\n<h2 id=\"doc-h\">Checks</h2>\n");
    match doctor::run(false, Some(&path)) {
        Err(e) => out.push_str(&format!(
            "<p class=\"alert\">The checks could not run: {}</p>\n",
            esc(&format!("{e:#}"))
        )),
        Ok(checks) => {
            out.push_str("<table class=\"checks\">\n<tbody>\n");
            for c in &checks {
                let (class, word) = level(c.level);
                out.push_str(&format!(
                    "<tr class=\"{class}\"><td><span class=\"lvl {class}\">{word}</span></td><th scope=\"row\">{}</th><td>{}</td></tr>\n",
                    esc(&c.name),
                    esc(&c.detail)
                ));
            }
            out.push_str("</tbody>\n</table>\n<p class=\"sub\">To repair a model or an install, run <code>fbrain doctor --fix</code>.</p>\n");
        }
    }
    out.push_str("</section>\n");
    out
}

/// What is installed for each harness, and whether every recorded entry is still there.
fn hooks_section() -> String {
    let mut out = String::from(
        "<section aria-labelledby=\"hook-h\">\n<h2 id=\"hook-h\">Installed hooks</h2>\n",
    );
    match harness::records() {
        Err(e) => out.push_str(&format!(
            "<p class=\"alert\">The installs cannot be read: {}</p>\n",
            esc(&format!("{e:#}"))
        )),
        Ok(recs) if recs.is_empty() => out.push_str(
            "<p class=\"plain\">Nothing is installed. <code>fbrain install</code> adds fbrain to Claude Code, Codex or OpenCode.</p>\n",
        ),
        Ok(recs) => {
            out.push_str("<table class=\"checks\">\n<tbody>\n");
            for r in &recs {
                let missing = harness::missing(r);
                let (class, word, detail) = if missing.is_empty() {
                    ("ok", "ok", format!("{} entries present", r.files.len()))
                } else {
                    ("fail", "fail", format!("missing: {}", missing.join("; ")))
                };
                out.push_str(&format!(
                    "<tr class=\"{class}\"><td><span class=\"lvl {class}\">{word}</span></td><th scope=\"row\">{}</th><td>{} <span class=\"sub\">binary <code>{}</code></span></td></tr>\n",
                    esc(r.harness.as_str()),
                    esc(&detail),
                    esc(&r.binary.display().to_string())
                ));
            }
            out.push_str("</tbody>\n</table>\n");
        }
    }
    out.push_str("</section>\n");
    out
}

fn lint_section(state: &State) -> String {
    let mut out =
        String::from("<section aria-labelledby=\"lint-h\">\n<h2 id=\"lint-h\">Notes</h2>\n");
    match lint::run(&state.brain, false, true) {
        Err(e) => out.push_str(&format!(
            "<p class=\"alert\">The lint could not run: {}</p>\n",
            esc(&format!("{e:#}"))
        )),
        Ok(issues) if issues.is_empty() => out.push_str(
            "<p class=\"plain\">No findings. Every note passes <code>fbrain lint</code>.</p>\n",
        ),
        Ok(issues) => {
            let fixable = issues.iter().filter(|i| i.fixable).count();
            out.push_str(&format!(
                "<p class=\"sub\">{} {}, {fixable} {} fix.</p>\n",
                issues.len(),
                if issues.len() == 1 {
                    "finding"
                } else {
                    "findings"
                },
                if fixable == 1 {
                    "has a mechanical"
                } else {
                    "have a mechanical"
                }
            ));
            if fixable > 0 {
                out.push_str(&format!(
                    "<form class=\"fixform\" method=\"post\" action=\"/health/fix\">\n<button class=\"btn primary\" type=\"submit\">Fix {fixable}</button>\n<span class=\"sub\">Runs what <code>fbrain lint --fix</code> does and commits the change.</span>\n</form>\n"
                ));
            }
            let mut by_rule: BTreeMap<&str, Vec<&lint::Issue>> = BTreeMap::new();
            for i in &issues {
                by_rule.entry(i.rule).or_default().push(i);
            }
            for (rule, list) in by_rule {
                out.push_str(&format!(
                    "<h3>{} <span class=\"sub\">{rule}, {}</span></h3>\n<ul class=\"issues\">\n",
                    esc(rule_name(rule)),
                    list.len()
                ));
                for i in list {
                    let code = format!("<code>{}</code>", esc(&i.rel_path));
                    // L012 names the brief that is missing, so there is no note to link to.
                    let name = if state.brain.path.join(&i.rel_path).exists() {
                        format!("<a href=\"{}\">{code}</a>", note_href(&i.rel_path))
                    } else {
                        code
                    };
                    let tag = match (i.fixable, i.warning) {
                        (true, _) => " <span class=\"tag\">fixable</span>",
                        (false, true) => " <span class=\"tag\">warning</span>",
                        (false, false) => "",
                    };
                    out.push_str(&format!("<li>{name} {}{tag}</li>\n", esc(&i.detail)));
                }
                out.push_str("</ul>\n");
            }
        }
    }
    out.push_str("</section>\n");
    out
}

/// `GET /health`
pub fn show(state: &State, query: &[(String, String)]) -> Reply {
    let flash = state.flash_of(query).map_or(String::new(), |f| notice(&f));
    let index = data::index_status(&state.brain, &state.cache_dir);
    let body = format!(
        "{}{flash}<p class=\"sub\">{} in <code>{}</code></p>\n{}{}{}",
        views::heading("Health"),
        esc(&index),
        esc(&state.brain.path.display().to_string()),
        checks_section(state),
        hooks_section(),
        lint_section(state)
    );
    Reply::html(
        200,
        views::frame(Screen::Health, "Health", &state.ctx(), "wide", "", &body),
    )
}

/// `POST /health/fix`: `lint --fix`, then back to the page with what it did.
pub fn fix(state: &State, request: &mut tiny_http::Request) -> Reply {
    if let Err(refusal) = super::read_form(state, request) {
        return refusal;
    }
    let brain = &state.brain;
    let before = match lint::run(brain, false, true) {
        Ok(i) => i.into_iter().filter(|i| i.fixable).collect::<Vec<_>>(),
        Err(e) => {
            return done(state, false, format!("Not fixed: {e:#}"));
        }
    };
    let head = |b: &crate::brain::Brain| {
        b.git_run(&["rev-parse", "HEAD"], &[])
            .ok()
            .map(|s| s.trim().to_string())
    };
    let had_git = matches!(brain.git_unavailable(), Ok(None));
    let old = head(brain);
    match lint::run(brain, true, true) {
        Err(e) => done(state, false, format!("Not fixed: {e:#}")),
        Ok(_) => {
            let mut text = String::new();
            if before.is_empty() {
                text.push_str("Nothing needed fixing.");
            } else {
                let list: Vec<String> = before
                    .iter()
                    .map(|i| format!("{} {} ({})", i.rule, i.rel_path, i.detail))
                    .collect();
                text.push_str(&format!("Fixed {}.", list.join("; ")));
            }
            if had_git {
                let new = head(brain);
                if new != old {
                    if let Some(sha) = new {
                        text.push_str(&format!(" Committed {}.", &sha[..sha.len().min(7)]));
                    }
                }
            } else {
                text.push_str(" The brain is not in git, so nothing was committed.");
            }
            done(state, true, text)
        }
    }
}

fn done(state: &State, ok: bool, text: String) -> Reply {
    let n = state.put_flash(Flash { ok, text });
    Reply::redirect(&format!("/health?done={n}"))
}
