//! The built-in driver: terminal consent, the map step, and the draft and interview loop.

use super::llm::{Llm, Msg};
use super::{chunk_tokens, chunks, collect, Cache, Chunk, Scope, Source, SourceKind, SUMMARISE};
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
}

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
        Input { editor }
    }

    /// `None` on end of input and on Ctrl-C.
    pub fn line(&mut self, prompt: &str) -> Option<String> {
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
/// nothing is sent until the owner presses Enter.
pub fn consent(
    sources: &[Source],
    llm: &Llm,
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
            eprintln!("  {}. [{mark}] {id}  {label}{size}", i + 1);
        }
        let answer = input("Type a number to toggle it, Enter to send, q to stop:")
            .map(|l| l.trim().to_string());
        match answer.as_deref() {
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
                let reply = llm.complete(SUMMARISE, &[Msg::User(c.text.clone())], &[])?;
                let s = reply
                    .text
                    .filter(|t| !t.trim().is_empty())
                    .ok_or_else(|| anyhow!("{} sent no text for {}", llm.base_url, c.source))?;
                cache.put(&key, c, &s)?;
                s
            }
        };
        out.push((c.source.clone(), c.n, summary));
    }
    Ok(out)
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
/// owner in plain text. `prior` is the proposals made earlier in the run.
/// Returns the proposals made here and whether the run must stop: `/done`, end of input, Ctrl-C
/// or a cap.
pub(crate) fn interview(
    llm: &Llm,
    tools: &Tools,
    done: serde_json::Value,
    notes: bool,
    prior: usize,
    input: &mut dyn FnMut(&str) -> Option<String>,
    out: &mut dyn Write,
) -> Result<(usize, bool)> {
    let system = format!("{DRAFT}\n\n{done}");
    if !llm.local {
        eprintln!(
            "about {}k tokens of context per turn",
            system.chars().count().div_ceil(4000)
        );
    }
    let by = format!("onboard:{}", llm.model);
    let specs: Vec<_> = Tools::specs()
        .into_iter()
        .filter(|s| notes || s.name == "propose")
        .collect();
    let mut msgs = vec![Msg::User("Start.".into())];
    let (mut made, mut scope_calls) = (0, 0);
    let (mut quiet_turns, mut quiet_calls) = (0, 0);
    for _ in 0..MAX_TURNS {
        let reply = llm.complete(&system, &msgs, &specs)?;
        msgs.push(Msg::Assistant {
            text: reply.text.clone(),
            calls: reply.calls.clone(),
        });
        let text = reply.text.unwrap_or_default();
        let spoke = !text.trim().is_empty();
        if spoke || reply.calls.is_empty() {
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
                    return Ok((made, true));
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
                        made += usize::from(c.name == "propose");
                        v.to_string()
                    }
                    Err(e) => format!("error: {e:#}"),
                };
                msgs.push(Msg::ToolResult { id: c.id, content });
                if prior + made >= MAX_PROPOSALS {
                    eprintln!("stopped after {MAX_PROPOSALS} proposals in one run");
                    return Ok((made, true));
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
                         Enter to continue, /done to stop:"
                    );
                    match input("") {
                        None => return Ok((made, true)),
                        Some(l) if l.trim() == "/done" => return Ok((made, true)),
                        Some(_) => {}
                    }
                }
            }
            continue;
        }
        (quiet_turns, quiet_calls) = (0, 0);
        let Some(mut answer) = input("> ") else {
            return Ok((made, true));
        };
        // A line ending in a backslash continues on the next one.
        while let Some(head) = answer.strip_suffix('\\') {
            let Some(more) = input("") else { break };
            answer = format!("{head}\n{more}");
        }
        if answer.trim() == "/done" {
            return Ok((made, true));
        }
        msgs.push(Msg::User(answer));
    }
    eprintln!("stopped after {MAX_TURNS} model turns");
    Ok((made, false))
}

/// Collect, consent, chunk, map and interview for one scope. `repos` are extra repos for `Me`;
/// `prior` is the proposals made earlier in the run. Returns the proposals made here and whether
/// the run must stop.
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
    prior: usize,
) -> Result<(usize, bool)> {
    let repo = repo.map(|r| r.canonicalize().unwrap_or_else(|_| r.to_path_buf()));
    if let (Scope::Project(name), Some(r)) = (scope, &repo) {
        let plain = crate::config::plain_path(r);
        if let Some(other) = crate::mcp::mapped_to_other(brain, name, &plain) {
            bail!("repo {plain} is already mapped to project {other}");
        }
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
    let ids = consent(&sources, llm, &mut |p| input.line(p))?;
    sources.retain(|s| ids.contains(&s.id));
    let notes = ids.iter().any(|i| i == BRAIN_NOTES);
    // The review items name notes and their open questions; they go to the model with the notes.
    if *scope == Scope::Review && !notes {
        bail!("review reads your notes; tick brain:notes to send them, or use a local endpoint");
    }
    let summaries = map_step(llm, &chunks(&sources, chunk_tokens()), cache)?;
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
        prior,
        &mut |p| input.line(p),
        &mut std::io::stdout(),
    )
}

/// `onboard`: `Me`, then `Project` for each repo. Returns the number of proposals made.
pub fn onboard(
    brain: &Brain,
    repos: &[PathBuf],
    llm: &Llm,
    brain_arg: Option<String>,
) -> Result<usize> {
    let scans = interview::scan_all(repos)?;
    let (mut input, cache, tools) = (Input::new(), Cache::open()?, Tools::new(brain_arg));
    let (mut n, stop) = run_scope(
        brain,
        &Scope::Me,
        None,
        repos,
        llm,
        &tools,
        &mut input,
        &cache,
        0,
    )?;
    if stop {
        return Ok(n);
    }
    for s in &scans {
        let scope = Scope::Project(s.name.clone());
        let (made, stop) = run_scope(
            brain,
            &scope,
            Some(&s.repo),
            &[],
            llm,
            &tools,
            &mut input,
            &cache,
            n,
        )?;
        n += made;
        if stop {
            break;
        }
    }
    Ok(n)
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
    Ok(run_scope(brain, &scope, repo, &[], llm, &tools, &mut input, &cache, 0)?.0)
}
