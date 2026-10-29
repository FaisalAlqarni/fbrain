//! The built-in driver: terminal consent, the map step, and the draft and interview loop.

use super::llm::{Llm, Msg};
use super::{
    builtin_chunk_tokens, chunks, collect, note_cuts, Cache, Chunk, Scope, Source, SourceKind,
    SUMMARISE,
};
use super::{done_reply, DRAFT};
use crate::brain::Brain;
use crate::interview;
use crate::mcp::Tools;
use crate::review::escape_text;
use anyhow::{anyhow, bail, Result};
use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

/// Owner input for the whole run: one line editor, so history works across answers, when stdin
/// is a terminal; plain lines otherwise.
pub struct Input {
    editor: Option<rustyline::DefaultEditor>,
    hinted: bool,
}

/// The prompt for an answer to the model; the first one of a run also prints the hint.
const ASK: &str = "> ";
const HINT: &str = "(type /next to move on, /done to finish)";

impl Default for Input {
    fn default() -> Self {
        Self::new()
    }
}

impl Input {
    pub fn new() -> Input {
        let editor = std::io::stdin()
            .is_terminal()
            .then(|| rustyline::DefaultEditor::new().ok())
            .flatten();
        Input {
            editor,
            hinted: false,
        }
    }

    /// `None` on end of input and on Ctrl-C.
    pub fn line(&mut self, prompt: &str) -> Option<String> {
        if prompt == ASK && !self.hinted {
            self.hinted = true;
            eprintln!("{HINT}");
        }
        if let Some(ed) = &mut self.editor {
            let l = ed.readline(prompt).ok()?;
            let _ = ed.add_history_entry(l.as_str());
            return Some(l);
        }
        eprint!("{prompt} ");
        let _ = std::io::stderr().flush();
        let mut l = String::new();
        match std::io::stdin().lock().read_line(&mut l) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(l.trim_end_matches(['\n', '\r']).to_string()),
        }
    }
}

fn kb(bytes: usize) -> usize {
    bytes.div_ceil(1024).max(1)
}

/// Consent id of the brain's own notes, offered to a remote endpoint through `search` and `get`.
pub const BRAIN_NOTES: &str = "brain:notes";
const BRAIN_NOTES_LABEL: &str = "your non-private brain notes, through search and get";

/// The ids the owner allows: the sources, then `brain:notes`. A local endpoint gets all of them
/// without a prompt; a remote one gets the list, with session logs and brain notes unticked, and
/// nothing is sent until the owner presses Enter. `earlier` is true when a scope of this run has
/// already sent data.
pub fn consent(
    sources: &[Source],
    llm: &Llm,
    earlier: bool,
    input: &mut dyn FnMut(&str) -> Option<String>,
) -> Result<Vec<String>> {
    // id, label, size in bytes (none for the brain notes), ticked by default
    let mut rows: Vec<(String, String, Option<usize>, bool)> = sources
        .iter()
        .map(|s| {
            let on = s.kind != SourceKind::Sessions;
            (s.id.clone(), s.label.clone(), Some(s.bytes()), on)
        })
        .collect();
    rows.push((BRAIN_NOTES.into(), BRAIN_NOTES_LABEL.into(), None, false));
    if llm.local {
        return Ok(rows.into_iter().map(|r| r.0).collect());
    }
    loop {
        eprintln!(
            "fbrain will send these to {} ({}):",
            llm.base_url, llm.model
        );
        for (i, (id, label, bytes, on)) in rows.iter().enumerate() {
            let mark = if *on { 'x' } else { ' ' };
            let size = bytes.map_or(String::new(), |b| format!(" ({} KB)", kb(b)));
            // The label can hold text from `gh`.
            eprintln!("  {}. [{mark}] {id}  {}{size}", i + 1, escape_text(label));
        }
        let answer = input("Type a number to toggle it, Enter to send, q to stop:")
            .map(|l| l.trim().to_string());
        match answer.as_deref() {
            None | Some("q") if earlier => bail!("stopped; nothing more was sent"),
            None | Some("q") => bail!("stopped; nothing was sent"),
            Some("") => break,
            Some(n) => match n.parse::<usize>() {
                Ok(i) if (1..=rows.len()).contains(&i) => rows[i - 1].3 = !rows[i - 1].3,
                _ => eprintln!("{n} is not a number in the list"),
            },
        }
    }
    Ok(rows.into_iter().filter(|r| r.3).map(|r| r.0).collect())
}

/// One plain completion; an empty reply is retried once. `None` when both replies are empty.
/// A reply's `reasoning` is never taken for the answer.
fn complete_text(llm: &Llm, system: &str, text: &str) -> Result<Option<String>> {
    for _ in 0..2 {
        let reply = llm.complete(system, &[Msg::User(text.to_string())], &[])?;
        if let Some(t) = reply.text.filter(|t| !t.trim().is_empty()) {
            return Ok(Some(t));
        }
    }
    Ok(None)
}

/// One plain completion per chunk without a cached summary. Returns `(source, n, summary)` for
/// every chunk, in order.
pub fn map_step(
    llm: &Llm,
    chunks: &[Chunk],
    cache: &Cache,
) -> Result<Vec<(String, usize, String)>> {
    let label = llm.label();
    let mut out = Vec::new();
    for (i, c) in chunks.iter().enumerate() {
        let key = Cache::key(c, &label);
        let summary = match cache.get(&key) {
            Some(s) => s,
            None => {
                eprintln!("summarising {}/{} {}", i + 1, chunks.len(), c.source);
                let Some(s) = complete_text(llm, SUMMARISE, &c.text)? else {
                    let cached = chunks
                        .iter()
                        .filter(|c| cache.get(&Cache::key(c, &label)).is_some())
                        .count();
                    bail!(
                        "{} sent no text for {} twice; {cached} of {} chunks are cached, \
                         rerun to continue",
                        llm.shown(),
                        c.source,
                        chunks.len()
                    );
                };
                cache.put(&key, c, &s)?;
                s
            }
        };
        out.push((c.source.clone(), c.n, summary));
    }
    Ok(out)
}

/// What a reduce completion is told, after the summarise instructions.
const REDUCE: &str = "The material above is not raw: it is summaries of earlier chunks, each \
                      headed by its source. Merge them into one shorter summary in the same \
                      form. Keep every point and its ref, and leave out repeats.";

/// Characters of summaries the draft system prompt may hold: a small local model reads about
/// 6k tokens of it, a remote one about 40k. `FBRAIN_TEST_REDUCE_CHARS` overrides both.
fn summary_budget(llm: &Llm) -> usize {
    std::env::var("FBRAIN_TEST_REDUCE_CHARS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(if llm.local { 24_000 } else { 160_000 })
}

/// Summarises the summaries, in groups that fit one chunk, until they fit `budget` characters.
/// It stops early when no group would hold two of them.
fn reduce(
    llm: &Llm,
    mut summaries: Vec<(String, usize, String)>,
    group_chars: usize,
    budget: usize,
) -> Result<Vec<(String, usize, String)>> {
    let total =
        |v: &[(String, usize, String)]| -> usize { v.iter().map(|s| s.2.chars().count()).sum() };
    while total(&summaries) > budget {
        let mut groups: Vec<String> = Vec::new();
        let (mut cur, mut used) = (String::new(), 0);
        for (source, n, s) in &summaries {
            let part = format!("[{source} {n}]\n{s}\n\n");
            let len = part.chars().count();
            if !cur.is_empty() && used + len > group_chars {
                groups.push(std::mem::take(&mut cur));
                used = 0;
            }
            cur.push_str(&part);
            used += len;
        }
        groups.push(cur);
        if groups.len() >= summaries.len() {
            break;
        }
        let system = format!("{SUMMARISE}\n\n{REDUCE}");
        let mut next = Vec::new();
        for (k, g) in groups.iter().enumerate() {
            eprintln!("shortening summaries {}/{}", k + 1, groups.len());
            let Some(s) = complete_text(llm, &system, g)? else {
                bail!(
                    "{} sent no text while shortening the summaries twice",
                    llm.shown()
                );
            };
            next.push(("summaries".to_string(), k + 1, s));
        }
        summaries = next;
    }
    Ok(summaries)
}

/// The most model calls one scope may use.
const MAX_TURNS: usize = 200;
/// Tool calls run per model reply; the rest get an error result.
const MAX_REPLY_CALLS: usize = 20;
/// Tool calls run in one scope.
const MAX_SCOPE_CALLS: usize = 300;
/// Successful proposals in one run.
const MAX_PROPOSALS: usize = 50;
/// Turns in a row with tool calls and no text before the owner is asked to continue.
const CHECKPOINT: usize = 10;

/// Draft and interview over the shared tools. The model gets the drafting instructions and the
/// done reply, may call `search`, `get` (only when `notes`) and `propose`, and talks to the
/// owner in plain text. `made` counts the proposals of the whole run and is raised as they are
/// made, so a caller still has it after an error.
/// Returns whether the run must stop: `/done`, end of input, Ctrl-C or a cap. `/next`, and a
/// scope that used up its turns, return false: the next scope goes on.
pub(crate) fn interview(
    llm: &Llm,
    tools: &Tools,
    done: serde_json::Value,
    notes: bool,
    made: &mut usize,
    input: &mut dyn FnMut(&str) -> Option<String>,
    out: &mut dyn Write,
) -> Result<bool> {
    let system = format!("{DRAFT}\n\n{done}");
    eprintln!(
        "about {}k tokens of context per turn",
        system.chars().count().div_ceil(4000)
    );
    // The same cap as the MCP client name.
    let by: String = format!("onboard:{}", llm.model)
        .chars()
        .take(crate::mcp::MAX_CLIENT_NAME)
        .collect();
    let specs: Vec<_> = Tools::specs()
        .into_iter()
        .filter(|s| notes || s.name == "propose")
        .collect();
    let mut msgs = vec![Msg::User("Start.".into())];
    let mut scope_calls = 0;
    let (mut quiet_turns, mut quiet_calls) = (0, 0);
    for _ in 0..MAX_TURNS {
        let reply = llm.complete(&system, &msgs, &specs)?;
        let text = reply.text.clone().unwrap_or_default();
        let spoke = !text.trim().is_empty();
        // A turn with no text and no calls says nothing; sending it back is a 400 on Anthropic.
        if spoke || !reply.calls.is_empty() {
            msgs.push(Msg::Assistant {
                text: reply.text.clone().filter(|_| spoke),
                calls: reply.calls.clone(),
            });
        }
        if spoke {
            writeln!(out, "{}", escape_text(&text))?;
        }
        if !reply.calls.is_empty() {
            let n = reply.calls.len();
            for (i, c) in reply.calls.into_iter().enumerate() {
                if i >= MAX_REPLY_CALLS {
                    let content = "error: too many tool calls in one reply".to_string();
                    msgs.push(Msg::ToolResult { id: c.id, content });
                    continue;
                }
                if scope_calls >= MAX_SCOPE_CALLS {
                    eprintln!("stopped after {MAX_SCOPE_CALLS} tool calls in one scope");
                    return Ok(true);
                }
                scope_calls += 1;
                let allowed = notes || c.name == "propose";
                let result = if allowed {
                    tools.call(&c.name, c.args, &by)
                } else {
                    Err(anyhow!("unknown tool: {}", c.name))
                };
                let content = match result {
                    Ok(v) => {
                        *made += usize::from(c.name == "propose");
                        v.to_string()
                    }
                    Err(e) => format!("error: {e:#}"),
                };
                msgs.push(Msg::ToolResult { id: c.id, content });
                if *made >= MAX_PROPOSALS {
                    eprintln!("stopped after {MAX_PROPOSALS} proposals in one run");
                    return Ok(true);
                }
            }
            if spoke {
                (quiet_turns, quiet_calls) = (0, 0);
            } else {
                quiet_turns += 1;
                quiet_calls += n;
                if quiet_turns % CHECKPOINT == 0 {
                    eprintln!(
                        "the model has made {quiet_calls} tool calls without a question. \
                         Enter to continue, /next to move on, /done to stop:"
                    );
                    match input("").as_deref().map(str::trim) {
                        None | Some("/done") => return Ok(true),
                        Some("/next") => return Ok(false),
                        Some(_) => {}
                    }
                }
            }
            continue;
        }
        (quiet_turns, quiet_calls) = (0, 0);
        let Some(mut answer) = input(ASK) else {
            return Ok(true);
        };
        // A line ending in a backslash continues on the next one.
        while let Some(head) = answer.strip_suffix('\\') {
            let Some(more) = input("") else { break };
            answer = format!("{head}\n{more}");
        }
        match answer.trim() {
            "/done" => return Ok(true),
            "/next" => return Ok(false),
            _ => {}
        }
        msgs.push(Msg::User(answer));
    }
    eprintln!("stopped after {MAX_TURNS} model turns");
    Ok(false)
}

/// Refuses a repo that another project already maps.
fn check_mapped(brain: &Brain, name: &str, repo: &std::path::Path) -> Result<()> {
    let repo = repo.canonicalize().unwrap_or_else(|_| repo.to_path_buf());
    let plain = crate::config::plain_path(&repo);
    if let Some(other) = crate::mcp::mapped_to_other(brain, name, &plain) {
        bail!("repo {plain} is already mapped to project {other}");
    }
    Ok(())
}

/// Collect, consent, chunk, map and interview for one scope. `repos` are extra repos for `Me`;
/// `made` is the proposals of the run so far, and `earlier` is true when a scope has already
/// sent data. Returns whether the run must stop.
#[allow(clippy::too_many_arguments)] // one call site per scope; a struct would only move the list
pub(crate) fn run_scope(
    brain: &Brain,
    scope: &Scope,
    repo: Option<&std::path::Path>,
    repos: &[PathBuf],
    llm: &Llm,
    tools: &Tools,
    input: &mut Input,
    cache: &Cache,
    earlier: bool,
    made: &mut usize,
) -> Result<bool> {
    let repo = repo.map(|r| r.canonicalize().unwrap_or_else(|_| r.to_path_buf()));
    if let (Scope::Project(name), Some(r)) = (scope, &repo) {
        check_mapped(brain, name, r)?;
    }
    let mut sources = collect(brain, scope, repo.as_deref())?;
    if *scope == Scope::Me && !repos.is_empty() {
        for scan in interview::scan_all(repos)? {
            for s in super::sources::project_sources(&scan.name, &scan.repo, false)? {
                if !sources.iter().any(|o| o.id == s.id) {
                    sources.push(s);
                }
            }
        }
    }
    let tokens = builtin_chunk_tokens();
    note_cuts(&mut sources, tokens);
    let ids = consent(&sources, llm, earlier, &mut |p| input.line(p))?;
    sources.retain(|s| ids.contains(&s.id));
    let notes = ids.iter().any(|i| i == BRAIN_NOTES);
    // The review items name notes and their open questions; they go to the model with the notes.
    if *scope == Scope::Review && !notes {
        bail!("review reads your notes; tick brain:notes to send them, or use a local endpoint");
    }
    let summaries = map_step(llm, &chunks(&sources, tokens), cache)?;
    let summaries = reduce(llm, summaries, tokens * 4, summary_budget(llm))?;
    let mut done = done_reply(brain, scope, repo.as_deref(), &summaries)?;
    if !notes {
        // Existing notes reach the model only when the owner allowed them.
        if let Some(o) = done.as_object_mut() {
            o.remove("notes");
            o.remove("paths");
        }
    }
    // Same as the MCP `onboard` tool: a BRIEF proposed in this run maps its repo.
    tools.set_onboarding(scope.clone(), repo);
    interview(
        llm,
        tools,
        done,
        notes,
        made,
        &mut |p| input.line(p),
        &mut std::io::stdout(),
    )
}

/// `Me`, then `Project` for each repo, until the owner ends the run. `made` is raised as
/// proposals are made.
fn onboard_scopes(
    brain: &Brain,
    repos: &[PathBuf],
    llm: &Llm,
    brain_arg: Option<String>,
    made: &mut usize,
) -> Result<()> {
    let scans = interview::scan_all(repos)?;
    // Before the Me scope spends anything: a refusal later would come after data was sent.
    for s in &scans {
        check_mapped(brain, &s.name, &s.repo)?;
    }
    let (mut input, cache, tools) = (Input::new(), Cache::open()?, Tools::new(brain_arg));
    let stop = run_scope(
        brain,
        &Scope::Me,
        None,
        repos,
        llm,
        &tools,
        &mut input,
        &cache,
        false,
        made,
    )?;
    if stop {
        return Ok(());
    }
    for s in &scans {
        eprintln!("next: project {}", s.name);
        let scope = Scope::Project(s.name.clone());
        let stop = run_scope(
            brain,
            &scope,
            Some(&s.repo),
            &[],
            llm,
            &tools,
            &mut input,
            &cache,
            true,
            made,
        )?;
        if stop {
            break;
        }
    }
    Ok(())
}

/// `onboard`: `Me`, then `Project` for each repo. Prints the proposals made before it returns,
/// error or not, so the owner knows what waits in the inbox.
pub fn onboard(
    brain: &Brain,
    repos: &[PathBuf],
    llm: &Llm,
    brain_arg: Option<String>,
) -> Result<()> {
    let mut made = 0;
    let result = onboard_scopes(brain, repos, llm, brain_arg, &mut made);
    println!("proposals made: {made}; run fbrain review");
    result
}

/// `interview <project> [--repo]` or `interview --review`. Returns the number of proposals made.
pub fn run_interview(
    brain: &Brain,
    project: Option<&str>,
    repo: Option<&std::path::Path>,
    llm: &Llm,
    brain_arg: Option<String>,
) -> Result<usize> {
    let scope = match project {
        Some(p) => Scope::Project(p.to_string()),
        None => Scope::Review,
    };
    let (mut input, cache, tools) = (Input::new(), Cache::open()?, Tools::new(brain_arg));
    let mut made = 0;
    run_scope(
        brain,
        &scope,
        repo,
        &[],
        llm,
        &tools,
        &mut input,
        &cache,
        false,
        &mut made,
    )?;
    Ok(made)
}
