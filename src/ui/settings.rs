//! The settings screen: the user config (brains, repo maps, serve idle time, the `[llm]` table
//! shown without its key) and the brain's `.fbrain.toml` (`[auto_approve]` and the repo maps of
//! its projects) as a form, and the theme.
//!
//! A save is two steps. The form is posted to a preview, which builds the new text of each file
//! with `toml_edit` (comments and keys it does not own stay), checks it with the same parsing the
//! rest of fbrain uses, and shows the diff; nothing is written. Writing needs a second, confirming
//! post, which builds the text again and refuses if a file changed in between. A key is never
//! sent to the browser, not even in the diff.

use super::decide::{draw, notice, stat};
use super::diff;
use super::html::{esc, esc_text};
use super::views::{self, Screen};
use super::{Flash, Reply, State};
use crate::brain::BrainConfig;
use crate::config::{self, AutoApprove, UserConfig};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

/// The submitted form: every field in order.
pub struct Fields(Vec<(String, String)>);

impl Fields {
    fn one(&self, k: &str) -> &str {
        self.0
            .iter()
            .find(|(n, _)| n == k)
            .map_or("", |(_, v)| v.as_str())
    }

    fn has(&self, k: &str) -> bool {
        self.0.iter().any(|(n, _)| n == k)
    }

    fn all(&self, k: &str) -> Vec<&str> {
        self.0
            .iter()
            .filter(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    /// Rows `<prefix>_a_<i>` and `<prefix>_b_<i>` that are not both empty.
    fn rows(&self, prefix: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for i in 0..64 {
            let a = self.one(&format!("{prefix}_a_{i}")).trim().to_string();
            let b = self.one(&format!("{prefix}_b_{i}")).trim().to_string();
            if !(a.is_empty() && b.is_empty()) {
                out.push((a, b));
            }
        }
        out
    }
}

/// What the form shows, as text.
struct Form {
    serve_idle: String,
    default: String,
    brains: Vec<(String, String)>,
    maps: Vec<(String, String)>,
    /// Whether the form carries the `[auto_approve]` and project fields at all.
    aa_present: bool,
    enabled: bool,
    ops: Vec<String>,
    paths: String,
    max_conflict_score: String,
    max_bytes: String,
    undo_days: String,
    model_check: String,
    allow_remote: bool,
    /// `(project, repos one per line)`.
    projects: Vec<(String, String)>,
}

fn user_file() -> anyhow::Result<(PathBuf, String)> {
    let file = config::config_file()?;
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(anyhow::anyhow!("cannot read {}: {e}", file.display())),
    };
    Ok((file, text))
}

fn effective(state: &State) -> AutoApprove {
    state.brain.config.auto_approve.clone().unwrap_or_default()
}

fn model_check_word(a: &AutoApprove) -> &'static str {
    match a.model_check {
        config::ModelCheck::IfConfigured => "if-configured",
        config::ModelCheck::Off => "off",
    }
}

fn op_word(o: crate::proposals::Op) -> &'static str {
    super::inbox::op_word(o)
}

impl Form {
    fn current(state: &State) -> Form {
        let user = UserConfig::load().unwrap_or_default();
        let a = effective(state);
        Form {
            serve_idle: user
                .serve_idle_minutes
                .map_or(String::new(), |m| m.to_string()),
            default: user.default.clone().unwrap_or_default(),
            brains: user
                .brains
                .iter()
                .map(|b| (b.name.clone(), b.path.display().to_string()))
                .collect(),
            maps: user
                .maps
                .iter()
                .map(|m| (m.repo_prefix.display().to_string(), m.brain.clone()))
                .collect(),
            aa_present: true,
            enabled: a.enabled,
            ops: a.ops.iter().map(|o| op_word(*o).to_string()).collect(),
            paths: a.paths.join("\n"),
            max_conflict_score: a.max_conflict_score.to_string(),
            max_bytes: a.max_bytes.to_string(),
            undo_days: a.undo_days.to_string(),
            model_check: model_check_word(&a).to_string(),
            allow_remote: a.allow_remote,
            projects: state
                .brain
                .config
                .projects
                .0
                .iter()
                .map(|(n, r)| (n.clone(), r.join("\n")))
                .collect(),
        }
    }

    fn from_fields(f: &Fields) -> Form {
        Form {
            serve_idle: f.one("serve_idle").trim().to_string(),
            default: f.one("default").trim().to_string(),
            brains: f.rows("brain"),
            maps: f.rows("map"),
            aa_present: f.has("aa_present"),
            enabled: f.has("aa_enabled"),
            ops: f.all("aa_ops").into_iter().map(String::from).collect(),
            paths: f.one("aa_paths").to_string(),
            max_conflict_score: f.one("aa_max_conflict_score").trim().to_string(),
            max_bytes: f.one("aa_max_bytes").trim().to_string(),
            undo_days: f.one("aa_undo_days").trim().to_string(),
            model_check: f.one("aa_model_check").to_string(),
            allow_remote: f.has("aa_allow_remote"),
            projects: f.rows("proj"),
        }
    }
}

/// The text with every `api_key` value hidden, for showing a diff.
fn redact(text: &str) -> String {
    text.lines()
        .map(|l| {
            let t = l.trim_start();
            let key = t.split(['=', ' ']).next().unwrap_or("");
            if key == "api_key" && t.contains('=') {
                let indent = &l[..l.len() - t.len()];
                format!("{indent}api_key = \"(hidden)\"")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ---------- building the new text ----------

type Doc = toml_edit::DocumentMut;

fn parse_doc(text: &str, what: &str) -> Result<Doc, String> {
    text.parse::<Doc>()
        .map_err(|e| format!("{what} does not parse now: {}", e.message()))
}

fn str_array(items: impl IntoIterator<Item = String>) -> toml_edit::Item {
    let mut a = toml_edit::Array::new();
    for i in items {
        a.push(i);
    }
    toml_edit::value(a)
}

fn rebuild_tables(doc: &mut Doc, key: &str, rows: &[(String, String)], names: [&str; 2]) {
    if rows.is_empty() {
        doc.remove(key);
        return;
    }
    let mut aot = toml_edit::ArrayOfTables::new();
    for (a, b) in rows {
        let mut t = toml_edit::Table::new();
        t[names[0]] = toml_edit::value(a.as_str());
        t[names[1]] = toml_edit::value(b.as_str());
        aot.push(t);
    }
    doc[key] = toml_edit::Item::ArrayOfTables(aot);
}

/// The new user config text, or what is wrong with the form.
fn build_user(old: &str, form: &Form) -> Result<String, Vec<String>> {
    let mut errs = Vec::new();
    let mut doc = parse_doc(old, "The user config").map_err(|e| vec![e])?;
    let current = UserConfig::load().unwrap_or_default();

    match form.serve_idle.as_str() {
        "" => {
            doc.remove("serve_idle_minutes");
        }
        s => match s.parse::<u64>() {
            Ok(m) if m >= 1 => {
                if current.serve_idle_minutes != Some(m) {
                    doc["serve_idle_minutes"] = toml_edit::value(m as i64);
                }
            }
            _ => errs.push("Idle minutes must be a whole number of at least 1.".to_string()),
        },
    }
    if form.default.is_empty() {
        doc.remove("default");
    } else if current.default.as_deref() != Some(form.default.as_str()) {
        doc["default"] = toml_edit::value(form.default.as_str());
    }
    let cur_brains: Vec<(String, String)> = current
        .brains
        .iter()
        .map(|b| (b.name.clone(), b.path.display().to_string()))
        .collect();
    if cur_brains != form.brains {
        rebuild_tables(&mut doc, "brain", &form.brains, ["name", "path"]);
    }
    let cur_maps: Vec<(String, String)> = current
        .maps
        .iter()
        .map(|m| (m.repo_prefix.display().to_string(), m.brain.clone()))
        .collect();
    if cur_maps != form.maps {
        rebuild_tables(&mut doc, "map", &form.maps, ["repo_prefix", "brain"]);
    }

    // The same checks the CLI relies on, and the references between the lists.
    let mut seen = std::collections::HashSet::new();
    for (n, p) in &form.brains {
        if n.is_empty() || p.is_empty() {
            errs.push("Every brain needs a name and a path.".to_string());
        } else if !seen.insert(n.clone()) {
            errs.push(format!("The brain name {n:?} is used twice."));
        }
    }
    if !form.default.is_empty() && !seen.contains(&form.default) {
        errs.push(format!(
            "The default brain {:?} is not in the list of brains.",
            form.default
        ));
    }
    for (prefix, brain) in &form.maps {
        if prefix.is_empty() || brain.is_empty() {
            errs.push("Every repo map needs a folder and a brain.".to_string());
        } else if !seen.contains(brain) {
            errs.push(format!(
                "The repo map for {prefix:?} names a brain, {brain:?}, that is not in the list."
            ));
        }
    }
    let text = doc.to_string();
    if let Err(e) = toml::from_str::<UserConfig>(&text) {
        errs.push(format!(
            "The user config would not be valid: {}",
            config::safe_message(e.message())
        ));
    }
    if errs.is_empty() {
        Ok(text)
    } else {
        Err(errs)
    }
}

fn lines_of(s: &str) -> Vec<String> {
    s.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

/// Sets `key` in `[auto_approve]`, making the table when there is none.
fn set_aa(doc: &mut Doc, errs: &mut Vec<String>, key: &str, item: toml_edit::Item) {
    if doc.get("auto_approve").is_none() {
        doc["auto_approve"] = toml_edit::table();
    }
    match doc["auto_approve"].as_table_mut() {
        Some(t) => t[key] = item,
        None => errs.push("[auto_approve] in .fbrain.toml is not a table.".to_string()),
    }
}

/// The new `.fbrain.toml` text, or what is wrong with the form.
fn build_brain(
    old: &str,
    cur: &AutoApprove,
    projects: &[(String, Vec<String>)],
    form: &Form,
) -> Result<String, Vec<String>> {
    let mut errs = Vec::new();
    let mut doc = parse_doc(old, ".fbrain.toml").map_err(|e| vec![e])?;
    if !form.aa_present {
        return Ok(old.to_string());
    }
    if form.enabled != cur.enabled {
        set_aa(
            &mut doc,
            &mut errs,
            "enabled",
            toml_edit::value(form.enabled),
        );
    }
    let want_ops: Vec<&str> = ["add", "update"]
        .into_iter()
        .filter(|o| form.ops.iter().any(|x| x == o))
        .collect();
    let cur_ops: Vec<&str> = cur.ops.iter().map(|o| op_word(*o)).collect();
    let mut cur_sorted = cur_ops.clone();
    cur_sorted.sort_unstable();
    if want_ops != cur_sorted {
        set_aa(
            &mut doc,
            &mut errs,
            "ops",
            str_array(want_ops.iter().map(|s| s.to_string())),
        );
    }
    let want_paths = lines_of(&form.paths);
    if want_paths != cur.paths {
        set_aa(&mut doc, &mut errs, "paths", str_array(want_paths));
    }
    match form.max_conflict_score.parse::<f64>() {
        Ok(v) => {
            if (v as f32) != cur.max_conflict_score {
                set_aa(
                    &mut doc,
                    &mut errs,
                    "max_conflict_score",
                    toml_edit::value(v),
                );
            }
        }
        Err(_) => errs.push("The conflict score must be a number from 0 to 1.".to_string()),
    }
    match form.max_bytes.parse::<usize>() {
        Ok(v) => {
            if v != cur.max_bytes {
                set_aa(&mut doc, &mut errs, "max_bytes", toml_edit::value(v as i64));
            }
        }
        Err(_) => errs.push("Largest proposal must be a whole number of bytes.".to_string()),
    }
    match form.undo_days.parse::<u32>() {
        Ok(v) => {
            if v != cur.undo_days {
                set_aa(
                    &mut doc,
                    &mut errs,
                    "undo_days",
                    toml_edit::value(i64::from(v)),
                );
            }
        }
        Err(_) => errs.push("Undo days must be a whole number.".to_string()),
    }
    if form.model_check != model_check_word(cur) {
        set_aa(
            &mut doc,
            &mut errs,
            "model_check",
            toml_edit::value(form.model_check.as_str()),
        );
    }
    if form.allow_remote != cur.allow_remote {
        set_aa(
            &mut doc,
            &mut errs,
            "allow_remote",
            toml_edit::value(form.allow_remote),
        );
    }

    // Repo maps of the projects.
    let want: Vec<(String, Vec<String>)> = form
        .projects
        .iter()
        .filter(|(n, _)| !n.is_empty())
        .map(|(n, r)| (n.clone(), lines_of(r)))
        .collect();
    if want != projects {
        for (n, _) in projects {
            if !want.iter().any(|(w, _)| w == n) {
                if let Some(t) = doc.get_mut("projects").and_then(|p| p.as_table_mut()) {
                    t.remove(n);
                }
            }
        }
        for (n, repos) in &want {
            if projects.iter().any(|(p, r)| p == n && r == repos) {
                continue;
            }
            if doc.get("projects").is_none() {
                let mut t = toml_edit::Table::new();
                t.set_implicit(true);
                doc["projects"] = toml_edit::Item::Table(t);
            }
            match doc["projects"].as_table_mut() {
                Some(t) => {
                    if t.get(n).is_none() {
                        t[n.as_str()] = toml_edit::table();
                    }
                    match t[n.as_str()].as_table_mut() {
                        Some(pt) => pt["repos"] = str_array(repos.clone()),
                        None => errs.push(format!("[projects.{n}] is not a table.")),
                    }
                }
                None => errs.push("[projects] in .fbrain.toml is not a table.".to_string()),
            }
        }
    }
    let text = doc.to_string();
    // The same parsing `Brain::open` does, which holds the validation of `[auto_approve]`.
    if let Err(e) = toml::from_str::<BrainConfig>(&text) {
        errs.push(format!(".fbrain.toml would not be valid: {}", e.message()));
    }
    if errs.is_empty() {
        Ok(text)
    } else {
        Err(errs)
    }
}

// ---------- plan ----------

struct Plan {
    /// `(old, new)` of each file that changes.
    user: Option<(String, String)>,
    brain: Option<(String, String)>,
}

fn brain_file(state: &State) -> PathBuf {
    state.brain.path.join(".fbrain.toml")
}

fn plan(state: &State, form: &Form) -> Result<Plan, Vec<String>> {
    let (_, user_old) = user_file().map_err(|e| vec![format!("{e:#}")])?;
    let brain_old = std::fs::read_to_string(brain_file(state))
        .map_err(|e| vec![format!("cannot read .fbrain.toml: {e}")])?;
    let mut errs = Vec::new();
    let user_new = match build_user(&user_old, form) {
        Ok(t) => Some(t),
        Err(e) => {
            errs.extend(e);
            None
        }
    };
    let brain_new = match build_brain(
        &brain_old,
        &effective(state),
        &state.brain.config.projects.0,
        form,
    ) {
        Ok(t) => Some(t),
        Err(e) => {
            errs.extend(e);
            None
        }
    };
    if !errs.is_empty() {
        return Err(errs);
    }
    let change = |old: String, new: Option<String>| new.filter(|n| *n != old).map(|n| (old, n));
    Ok(Plan {
        user: change(user_old, user_new),
        brain: change(brain_old, brain_new),
    })
}

// ---------- pages ----------

fn llm_section() -> String {
    let mut out = String::from(
        "<section aria-labelledby=\"llm-h\">\n<h2 id=\"llm-h\">Model for automatic approval</h2>\n",
    );
    match config::llm_table() {
        Err(e) => out.push_str(&format!("<p class=\"warn\">The <code>[llm]</code> table cannot be read: {}</p>\n", esc(&format!("{e:#}")))),
        Ok(None) => out.push_str("<p class=\"plain\">Not configured. Without <code>[llm]</code> in the user config, fbrain stays model-free.</p>\n"),
        Ok(Some(t)) => {
            let text = |k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let endpoint = url::Url::parse(&text("base_url"))
                .ok()
                .and_then(|u| u.host_str().map(|h| match u.port() {
                    Some(p) => format!("{}://{h}:{p}", u.scheme()),
                    None => format!("{}://{h}", u.scheme()),
                }))
                .unwrap_or_else(|| "(the provider's default)".to_string());
            let key = if t.contains_key("api_key") || t.contains_key("api_key_env") {
                "set"
            } else {
                "not set"
            };
            out.push_str(&format!(
                "<table class=\"facts-table\">\n<tbody>\n<tr><th scope=\"row\">Provider</th><td>{}</td></tr>\n<tr><th scope=\"row\">Model</th><td>{}</td></tr>\n<tr><th scope=\"row\">Endpoint</th><td>{}</td></tr>\n<tr><th scope=\"row\">API key</th><td>{key}</td></tr>\n</tbody>\n</table>\n<p class=\"sub\">Edit it in the user config file. The key is never shown here.</p>\n",
                esc(&text("provider")),
                esc(&text("model")),
                esc(&endpoint)
            ));
        }
    }
    out.push_str("</section>\n");
    out
}

fn text_row(prefix: &str, i: usize, a: &str, b: &str, la: &str, lb: &str) -> String {
    format!(
        "<tr><td><input type=\"text\" name=\"{prefix}_a_{i}\" value=\"{}\" aria-label=\"{la} {}\" autocomplete=\"off\"></td><td><input type=\"text\" name=\"{prefix}_b_{i}\" value=\"{}\" aria-label=\"{lb} {}\" autocomplete=\"off\"></td></tr>\n",
        esc(a),
        i + 1,
        esc(b),
        i + 1
    )
}

fn form_html(f: &Form, user_path: &str) -> String {
    let mut out =
        String::from("<form class=\"settings\" method=\"post\" action=\"/settings/preview\">\n");
    // Brains.
    out.push_str(&format!(
        "<section aria-labelledby=\"br-h\">\n<h2 id=\"br-h\">Brains</h2>\n<p class=\"sub\">Kept in the user config, <code>{}</code>.</p>\n<table class=\"rows\">\n<thead><tr><th scope=\"col\">Name</th><th scope=\"col\">Folder</th></tr></thead>\n<tbody>\n",
        esc(user_path)
    ));
    let n = f.brains.len() + 2;
    for i in 0..n {
        let (a, b) = f.brains.get(i).cloned().unwrap_or_default();
        out.push_str(&text_row("brain", i, &a, &b, "Brain name", "Brain folder"));
    }
    out.push_str(&format!(
        "</tbody>\n</table>\n<p class=\"sub\">Clear both boxes of a row to remove a brain. Empty rows are for adding one.</p>\n<p class=\"row\"><label for=\"default\">Default brain</label> <input id=\"default\" name=\"default\" type=\"text\" value=\"{}\" autocomplete=\"off\"></p>\n</section>\n",
        esc(&f.default)
    ));
    // Repo maps and serve.
    out.push_str("<section aria-labelledby=\"map-h\">\n<h2 id=\"map-h\">Repo maps</h2>\n<p class=\"sub\">A repo folder (and everything under it) uses this brain.</p>\n<table class=\"rows\">\n<thead><tr><th scope=\"col\">Repo folder</th><th scope=\"col\">Brain</th></tr></thead>\n<tbody>\n");
    for i in 0..f.maps.len() + 2 {
        let (a, b) = f.maps.get(i).cloned().unwrap_or_default();
        out.push_str(&text_row("map", i, &a, &b, "Repo folder", "Brain"));
    }
    out.push_str(&format!(
        "</tbody>\n</table>\n<h3>Resident process</h3>\n<p class=\"row\"><label for=\"serve_idle\">Idle minutes before it exits</label> <input id=\"serve_idle\" name=\"serve_idle\" type=\"text\" inputmode=\"numeric\" size=\"6\" value=\"{}\" placeholder=\"30\" autocomplete=\"off\"></p>\n<p class=\"sub\">The process that keeps the search model loaded. Empty means 30.</p>\n</section>\n",
        esc(&f.serve_idle)
    ));
    // Automatic approval.
    let op = |o: &str| {
        format!(
            "<label><input type=\"checkbox\" name=\"aa_ops\" value=\"{o}\"{}> {o}</label>",
            if f.ops.iter().any(|x| x == o) {
                " checked"
            } else {
                ""
            }
        )
    };
    let sel = |v: &str, shown: &str| {
        format!(
            "<option value=\"{v}\"{}>{shown}</option>",
            if f.model_check == v { " selected" } else { "" }
        )
    };
    out.push_str(&format!(
        "<section aria-labelledby=\"aa-h\">\n<h2 id=\"aa-h\">Automatic approval</h2>\n<p class=\"sub\">In this brain's <code>.fbrain.toml</code>, under <code>[auto_approve]</code>. Notes under <code>me/</code>, decisions, protected notes, secrets, invalidate and supersede always need you.</p>\n<input type=\"hidden\" name=\"aa_present\" value=\"1\">\n<div class=\"field\"><label><input type=\"checkbox\" name=\"aa_enabled\" value=\"1\"{}> <b>Enabled</b></label><p class=\"hint\">Off by default. When on, fbrain approves narrow, low-risk proposals itself and you can undo each one.</p></div>\n<div class=\"field\"><b>Kinds</b> <span class=\"kinds\">{} {}</span><p class=\"hint\">Which kinds may be approved automatically.</p></div>\n<div class=\"field\"><label for=\"aa_paths\"><b>Paths</b></label><textarea id=\"aa_paths\" name=\"aa_paths\" rows=\"3\" spellcheck=\"false\">{}</textarea><p class=\"hint\">Only notes matching these patterns, one per line. <code>*</code> stays inside a folder, <code>**</code> crosses folders.</p></div>\n<div class=\"field\"><label for=\"aa_max_conflict_score\"><b>Similar score limit</b></label> <input id=\"aa_max_conflict_score\" name=\"aa_max_conflict_score\" type=\"text\" inputmode=\"decimal\" size=\"6\" value=\"{}\"><p class=\"hint\">A proposal whose Similar score to an existing note is this or more goes to you. 0 to 1.</p></div>\n<div class=\"field\"><label for=\"aa_max_bytes\"><b>Largest proposal</b></label> <input id=\"aa_max_bytes\" name=\"aa_max_bytes\" type=\"text\" inputmode=\"numeric\" size=\"8\" value=\"{}\"><p class=\"hint\">In bytes. Bigger ones go to you.</p></div>\n<div class=\"field\"><label for=\"aa_undo_days\"><b>Undo window</b></label> <input id=\"aa_undo_days\" name=\"aa_undo_days\" type=\"text\" inputmode=\"numeric\" size=\"4\" value=\"{}\"><p class=\"hint\">Days an automatic change can be undone. 1 to 365.</p></div>\n<div class=\"field\"><label for=\"aa_model_check\"><b>Model check</b></label> <select id=\"aa_model_check\" name=\"aa_model_check\">{}{}</select><p class=\"hint\"><code>if-configured</code> asks the model in <code>[llm]</code> as an extra gate when there is one. <code>off</code> never uses it.</p></div>\n<div class=\"field\"><label><input type=\"checkbox\" name=\"aa_allow_remote\" value=\"1\"{}> <b>Allow a remote model</b></label><p class=\"hint\">Lets the model check use an <code>[llm]</code> endpoint that is not on this machine. The proposal text is sent to it.</p></div>\n</section>\n",
        if f.enabled { " checked" } else { "" },
        op("add"),
        op("update"),
        esc_text(&f.paths),
        esc(&f.max_conflict_score),
        esc(&f.max_bytes),
        esc(&f.undo_days),
        sel("if-configured", "if-configured"),
        sel("off", "off"),
        if f.allow_remote { " checked" } else { "" },
    ));
    // Projects.
    out.push_str("<section aria-labelledby=\"pr-h\">\n<h2 id=\"pr-h\">Project repos</h2>\n<p class=\"sub\">In <code>.fbrain.toml</code>, <code>[projects.&lt;name&gt;] repos</code>: the folders that belong to each project, one per line. Briefs use them.</p>\n<table class=\"rows\">\n<thead><tr><th scope=\"col\">Project</th><th scope=\"col\">Repo folders</th></tr></thead>\n<tbody>\n");
    for i in 0..f.projects.len() + 1 {
        let (a, b) = f.projects.get(i).cloned().unwrap_or_default();
        out.push_str(&format!(
            "<tr><td><input type=\"text\" name=\"proj_a_{i}\" value=\"{}\" aria-label=\"Project {}\" autocomplete=\"off\"></td><td><textarea name=\"proj_b_{i}\" rows=\"2\" aria-label=\"Repo folders of project {}\" spellcheck=\"false\">{}</textarea></td></tr>\n",
            esc(&a),
            i + 1,
            i + 1,
            esc_text(&b)
        ));
    }
    out.push_str("</tbody>\n</table>\n</section>\n");
    out.push_str("<p class=\"row savebar\"><button class=\"btn primary\" type=\"submit\">Review the changes</button><span class=\"sub\">Nothing is written until you confirm.</span></p>\n</form>\n");
    out
}

fn page(state: &State, body: &str, status: u16) -> Reply {
    Reply::html(
        status,
        views::frame(Screen::Settings, "Settings", &state.ctx(), "wide", "", body),
    )
}

fn alerts(errs: &[String]) -> String {
    let mut out = String::from(
        "<div class=\"alert\" role=\"alert\"><p><b>Nothing was written.</b></p><ul>\n",
    );
    for e in errs {
        out.push_str(&format!("<li>{}</li>\n", esc(e)));
    }
    out.push_str("</ul></div>\n");
    out
}

fn full_page(state: &State, form: &Form, lead: &str, status: u16) -> Reply {
    let user_path = config::config_file().map_or(String::new(), |p| p.display().to_string());
    let body = format!(
        "{}{lead}{}{}{}",
        views::heading("Settings"),
        form_html(form, &user_path),
        llm_section(),
        views::theme_section(&state.ctx())
    );
    page(state, &body, status)
}

/// `GET /settings`
pub fn show(state: &State, query: &[(String, String)]) -> Reply {
    let lead = state.flash_of(query).map_or(String::new(), |f| notice(&f));
    full_page(state, &Form::current(state), &lead, 200)
}

/// The posted fields with line breaks as LF. Browsers send CRLF, and a CR left in a value would
/// reach the preview's hidden fields as the visible text `\x0d`.
fn fields(state: &State, request: &mut tiny_http::Request) -> Result<Fields, Reply> {
    super::read_form(state, request).map(|f| {
        Fields(
            f.into_iter()
                .map(|(k, v)| (k, v.replace("\r\n", "\n")))
                .collect(),
        )
    })
}

fn hidden(f: &Fields) -> String {
    let mut out = String::new();
    for (k, v) in &f.0 {
        if matches!(k.as_str(), "old_user" | "old_brain") {
            continue;
        }
        out.push_str(&format!(
            "<input type=\"hidden\" name=\"{}\" value=\"{}\">\n",
            esc(k),
            esc_text(v)
        ));
    }
    out
}

fn diff_block(title: &str, old: &str, new: &str) -> String {
    let lines = diff::lines(&redact(old), &redact(new));
    format!(
        "<section class=\"diffwrap\">\n<h2>{} {}</h2>\n<div class=\"diff\" role=\"region\" aria-label=\"Diff of {}\" tabindex=\"0\">\n{}</div>\n</section>\n",
        esc(title),
        stat(&lines),
        esc(title),
        draw(&lines)
    )
}

/// `POST /settings/preview`: check the form and show the diff. Writes nothing.
pub fn preview(state: &State, request: &mut tiny_http::Request) -> Reply {
    let f = match fields(state, request) {
        Ok(f) => f,
        Err(r) => return r,
    };
    let form = Form::from_fields(&f);
    let plan = match plan(state, &form) {
        Ok(p) => p,
        Err(errs) => return full_page(state, &form, &alerts(&errs), 422),
    };
    if plan.user.is_none() && plan.brain.is_none() {
        let lead = "<p class=\"notice\" role=\"status\">Nothing to change: the form matches the files.</p>\n";
        return full_page(state, &form, lead, 200);
    }
    let mut body = format!(
        "{}<p class=\"sub\">This is what would change. Nothing is written yet.</p>\n",
        views::heading("Review the changes")
    );
    let (mut old_user, mut old_brain) = (String::new(), String::new());
    if let Some((old, new)) = &plan.user {
        let path =
            config::config_file().map_or("config.toml".to_string(), |p| p.display().to_string());
        body.push_str(&diff_block(&path, old, new));
        old_user = hash(old);
    }
    if let Some((old, new)) = &plan.brain {
        body.push_str(&diff_block(
            &brain_file(state).display().to_string(),
            old,
            new,
        ));
        old_brain = hash(old);
    }
    body.push_str(&format!(
        "<form class=\"decide confirm\" method=\"post\" action=\"/settings/save\">\n{}<input type=\"hidden\" name=\"old_user\" value=\"{old_user}\">\n<input type=\"hidden\" name=\"old_brain\" value=\"{old_brain}\">\n<p class=\"row\"><button class=\"btn primary\" type=\"submit\">Write these changes</button> <a class=\"btn\" href=\"/settings\">Cancel</a><span class=\"sub\">The brain file is written, not committed.</span></p>\n</form>\n",
        hidden(&f)
    ));
    page(state, &body, 200)
}

fn old_hash(planned: &Option<(String, String)>) -> String {
    planned.as_ref().map_or(String::new(), |(old, _)| hash(old))
}

/// `POST /settings/save`: the confirming post. Builds the text again and refuses if a file changed
/// since the preview.
pub fn save(state: &State, request: &mut tiny_http::Request) -> Reply {
    let f = match fields(state, request) {
        Ok(f) => f,
        Err(r) => return r,
    };
    let form = Form::from_fields(&f);
    let plan = match plan(state, &form) {
        Ok(p) => p,
        Err(errs) => return full_page(state, &form, &alerts(&errs), 422),
    };
    if old_hash(&plan.user) != f.one("old_user") || old_hash(&plan.brain) != f.one("old_brain") {
        let errs =
            ["A settings file changed after the preview. Review the changes again.".to_string()];
        return full_page(state, &form, &alerts(&errs), 409);
    }
    let mut written = Vec::new();
    if let Some((_, new)) = &plan.user {
        let written_to = config::user_config_dir().and_then(|dir| {
            std::fs::create_dir_all(&dir)?;
            crate::review::write_atomic(&dir, "config.toml", new.as_bytes())?;
            Ok(dir.join("config.toml"))
        });
        match written_to {
            Ok(p) => written.push(p.display().to_string()),
            Err(e) => {
                return full_page(
                    state,
                    &form,
                    &alerts(&[format!("Could not write the user config: {e:#}")]),
                    500,
                )
            }
        }
    }
    if let Some((_, new)) = &plan.brain {
        match crate::review::write_atomic(&state.brain.path, ".fbrain.toml", new.as_bytes()) {
            Ok(()) => written.push(brain_file(state).display().to_string()),
            Err(e) => {
                return full_page(
                    state,
                    &form,
                    &alerts(&[format!("Could not write .fbrain.toml: {e:#}")]),
                    500,
                )
            }
        }
    }
    let text = if written.is_empty() {
        "Nothing to change.".to_string()
    } else {
        format!("Saved {}.", written.join(" and "))
    };
    let n = state.put_flash(Flash { ok: true, text });
    Reply::redirect(&format!("/settings?done={n}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_hidden_wherever_it_sits() {
        let t = "default = \"a\"\n[llm]\napi_key = \"sk-SECRET\"\n  api_key=\"sk-SECRET2\"\napi_key_env = \"MY_KEY\"\nmodel = \"x\"\n";
        let r = redact(t);
        assert!(!r.contains("SECRET"), "{r}");
        assert!(
            r.contains("api_key_env = \"MY_KEY\"") && r.contains("model = \"x\""),
            "{r}"
        );
        assert_eq!(r.matches("api_key = \"(hidden)\"").count(), 2);
    }

    #[test]
    fn rows_skip_empty_pairs() {
        let f = Fields(vec![
            ("x_a_0".into(), "a".into()),
            ("x_b_0".into(), "b".into()),
            ("x_a_1".into(), " ".into()),
            ("x_b_1".into(), "".into()),
            ("x_a_2".into(), "".into()),
            ("x_b_2".into(), "c".into()),
        ]);
        assert_eq!(
            f.rows("x"),
            [
                ("a".to_string(), "b".to_string()),
                (String::new(), "c".to_string())
            ]
        );
    }

    #[test]
    fn hashes_differ_with_the_text() {
        assert_ne!(hash("a"), hash("b"));
        assert_eq!(hash("a"), hash("a"));
        assert_eq!(hash("").len(), 64);
    }
}
