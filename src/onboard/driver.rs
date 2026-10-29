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

/// The ids the owner allows. A local endpoint gets every source without a prompt; a remote one
/// gets the list, with session logs unticked, and nothing is sent until the owner presses Enter.
pub fn consent(
    sources: &[Source],
    llm: &Llm,
    input: &mut dyn FnMut(&str) -> Option<String>,
) -> Result<Vec<String>> {
    if llm.local {
        return Ok(sources.iter().map(|s| s.id.clone()).collect());
    }
    let mut on: Vec<bool> = sources
        .iter()
        .map(|s| s.kind != SourceKind::Sessions)
        .collect();
    loop {
        eprintln!(
            "fbrain will send these to {} ({}):",
            llm.base_url, llm.model
        );
        for (i, s) in sources.iter().enumerate() {
            let mark = if on[i] { 'x' } else { ' ' };
            eprintln!(
                "  {}. [{mark}] {}  {} ({} KB)",
                i + 1,
                s.id,
                s.label,
                kb(s.bytes())
            );
        }
        let answer = input("Type a number to toggle it, Enter to send, q to stop:")
            .map(|l| l.trim().to_string());
        match answer.as_deref() {
            None | Some("q") => bail!("stopped; nothing was sent"),
            Some("") => break,
            Some(n) => match n.parse::<usize>() {
                Ok(i) if (1..=sources.len()).contains(&i) => on[i - 1] = !on[i - 1],
                _ => eprintln!("{n} is not a number in the list"),
            },
        }
    }
    Ok(sources
        .iter()
        .zip(on)
        .filter(|(_, on)| *on)
        .map(|(s, _)| s.id.clone())
        .collect())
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

/// Draft and interview over the shared tools. The model gets the drafting instructions and the
/// done reply, may call `search`, `get` and `propose`, and talks to the owner in plain text.
/// `/done` or end of input stops it. Returns the number of `propose` calls that succeeded.
pub(crate) fn interview(
    llm: &Llm,
    tools: &Tools,
    done: serde_json::Value,
    input: &mut dyn FnMut(&str) -> Option<String>,
    out: &mut dyn Write,
) -> Result<usize> {
    let system = format!("{DRAFT}\n\n{done}");
    if !llm.local {
        eprintln!(
            "about {}k tokens of context per turn",
            system.chars().count().div_ceil(4000)
        );
    }
    let by = format!("onboard:{}", llm.model);
    let specs = Tools::specs();
    let mut msgs = vec![Msg::User("Start.".into())];
    let mut made = 0;
    for _ in 0..MAX_TURNS {
        let reply = llm.complete(&system, &msgs, &specs)?;
        msgs.push(Msg::Assistant {
            text: reply.text.clone(),
            calls: reply.calls.clone(),
        });
        let text = reply.text.unwrap_or_default();
        if !text.trim().is_empty() || reply.calls.is_empty() {
            writeln!(out, "{}", escape_text(&text))?;
        }
        if !reply.calls.is_empty() {
            for c in reply.calls {
                let content = match tools.call(&c.name, c.args, &by) {
                    Ok(v) => {
                        made += usize::from(c.name == "propose");
                        v.to_string()
                    }
                    Err(e) => format!("error: {e:#}"),
                };
                msgs.push(Msg::ToolResult { id: c.id, content });
            }
            continue;
        }
        let Some(mut answer) = input("> ") else {
            return Ok(made);
        };
        // A line ending in a backslash continues on the next one.
        while let Some(head) = answer.strip_suffix('\\') {
            let Some(more) = input("") else { break };
            answer = format!("{head}\n{more}");
        }
        if answer.trim() == "/done" {
            return Ok(made);
        }
        msgs.push(Msg::User(answer));
    }
    eprintln!("stopped after {MAX_TURNS} model turns");
    Ok(made)
}

/// Collect, consent, chunk, map and interview for one scope. `repos` are extra repos for `Me`.
/// Returns the number of proposals made.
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
) -> Result<usize> {
    let mut sources = collect(brain, scope, repo)?;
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
    let summaries = map_step(llm, &chunks(&sources, chunk_tokens()), cache)?;
    let repo = repo.map(|r| r.canonicalize().unwrap_or_else(|_| r.to_path_buf()));
    let done = done_reply(brain, scope, repo.as_deref(), &summaries)?;
    // Same as the MCP `onboard` tool: a BRIEF proposed in this run maps its repo.
    tools.set_onboarding(scope.clone(), repo);
    interview(
        llm,
        tools,
        done,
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
    let mut n = run_scope(
        brain,
        &Scope::Me,
        None,
        repos,
        llm,
        &tools,
        &mut input,
        &cache,
    )?;
    for s in &scans {
        let scope = Scope::Project(s.name.clone());
        n += run_scope(
            brain,
            &scope,
            Some(&s.repo),
            &[],
            llm,
            &tools,
            &mut input,
            &cache,
        )?;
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
    run_scope(brain, &scope, repo, &[], llm, &tools, &mut input, &cache)
}
