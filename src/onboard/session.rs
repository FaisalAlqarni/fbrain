//! One onboarding run: the chunks, how far the agent has got, and the summaries so far.

use super::chunk::{Cache, Chunk};
use super::{Scope, SUMMARISE};
use crate::brain::Brain;
use crate::interview::{self, ReviewItem};
use crate::note::Note;
use crate::search::{self, Surface};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

/// Instructions for drafting notes and interviewing the owner.
pub const DRAFT: &str = include_str!("draft.md");

/// Most characters of summaries in one MCP page (about 20k tokens).
const PAGE_CHARS: usize = 80_000;

/// Chunk size when nothing overrides it.
const DEFAULT_CHUNK_TOKENS: usize = 8000;

fn test_chunk_tokens() -> Option<usize> {
    std::env::var("FBRAIN_TEST_CHUNK_TOKENS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0)
}

/// Chunk size for the MCP path: `FBRAIN_TEST_CHUNK_TOKENS` when set and above zero, else 8000.
/// The agent's own model sets the limit there, so `[llm]` does not apply.
pub fn chunk_tokens() -> usize {
    test_chunk_tokens().unwrap_or(DEFAULT_CHUNK_TOKENS)
}

/// Chunk size for the built-in driver: the test knob, then `[llm]` (its `chunk_tokens`, or 3000
/// for a local endpoint), else 8000.
pub fn builtin_chunk_tokens() -> usize {
    test_chunk_tokens()
        .or_else(super::llm::configured_chunk_tokens)
        .unwrap_or(DEFAULT_CHUNK_TOKENS)
}

const RULES: &str = "Summarise only this chunk, keep the source refs, and send it with \
                     onboard_summary using the cursor.";

pub struct Session {
    pub scope: Scope,
    pub repo: Option<String>,
    chunks: Vec<Chunk>,
    next: usize,
    summaries: Vec<(String, usize, String)>,
    nonce: String,
    model: String,
}

impl Session {
    /// Starts at the first chunk with no cached summary.
    pub fn start(
        scope: Scope,
        repo: Option<String>,
        chunks: Vec<Chunk>,
        model: String,
        cache: &Cache,
    ) -> Result<Session> {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).map_err(|e| anyhow!("no randomness for the cursor: {e}"))?;
        let mut s = Session {
            scope,
            repo,
            chunks,
            next: 0,
            summaries: Vec::new(),
            nonce: b.iter().map(|x| format!("{x:02x}")).collect(),
            model,
        };
        s.skip_cached(cache);
        Ok(s)
    }

    fn skip_cached(&mut self, cache: &Cache) {
        while let Some(c) = self.chunks.get(self.next) {
            let Some(summary) = cache.get(&Cache::key(c, &self.model)) else {
                break;
            };
            self.summaries.push((c.source.clone(), c.n, summary));
            self.next += 1;
        }
    }

    /// Stores the summary for the pending chunk and moves on. The cursor must be the one the
    /// last reply gave.
    pub fn answer(&mut self, cursor: &str, summary: &str, cache: &Cache) -> Result<()> {
        let chunk = self
            .chunks
            .get(self.next)
            .filter(|_| cursor == self.cursor())
            .ok_or_else(|| anyhow!("unknown cursor; call onboard again"))?;
        cache.put(&Cache::key(chunk, &self.model), chunk, summary)?;
        self.summaries
            .push((chunk.source.clone(), chunk.n, summary.to_string()));
        self.next += 1;
        self.skip_cached(cache);
        Ok(())
    }

    /// True when every chunk has a summary.
    pub fn is_done(&self) -> bool {
        self.next >= self.chunks.len()
    }

    pub fn summaries(&self) -> &[(String, usize, String)] {
        &self.summaries
    }

    fn cursor(&self) -> String {
        format!("{}:{}", self.nonce, self.next)
    }

    /// The pending chunk, or all summaries when none is left.
    pub fn reply(&self, first: bool) -> Result<Value> {
        let Some(c) = self.chunks.get(self.next) else {
            return Ok(json!({"done": true, "summaries": summaries_json(&self.summaries)}));
        };
        let mut v = json!({
            "cursor": self.cursor(),
            "chunk": {"source": c.source, "n": c.n, "of": c.of, "text": c.text},
            "remaining": self.chunks.len() - self.next - 1,
            "rules": RULES,
        });
        if first {
            v["instructions"] = json!(SUMMARISE);
        }
        Ok(v)
    }
}

/// Rejects a consent id that is not among `known`.
pub fn check_consent(consent: &[String], known: &[&str]) -> Result<()> {
    if let Some(bad) = consent.iter().find(|c| !known.contains(&c.as_str())) {
        bail!("unknown source id: {bad}");
    }
    Ok(())
}

fn summaries_json(summaries: &[(String, usize, String)]) -> Vec<Value> {
    summaries
        .iter()
        .map(|(source, n, summary)| json!({"source": source, "n": n, "summary": summary}))
        .collect()
}

/// Index ranges that pack the summaries in order into pages of at most `PAGE_CHARS`
/// characters; one empty page when there are none. Page 1 also carries the notes and the
/// instructions, `reserved` characters, so it has that much less room.
pub fn pages(summaries: &[(String, usize, String)], reserved: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut start, mut used) = (0, reserved);
    for (i, (_, _, s)) in summaries.iter().enumerate() {
        let len = s.chars().count();
        if i > start && used + len > PAGE_CHARS {
            out.push(start..i);
            (start, used) = (i, 0);
        }
        used += len;
    }
    out.push(start..summaries.len());
    out
}

/// The `interview --review` items whose note MCP may show; a private note's item is dropped.
pub fn review_items(brain: &Brain) -> Result<Vec<ReviewItem>> {
    let mut hidden = HashSet::new();
    for n in brain.notes()? {
        // A note that cannot be read is treated as hidden.
        let shown = std::fs::read_to_string(&n.abs_path)
            .is_ok_and(|text| search::expose(&Note::parse(&n.rel_path, &text), Surface::Mcp));
        if !shown {
            hidden.insert(n.rel_path);
        }
    }
    let mut items = interview::review_items(brain, &interview::today())?;
    items.retain(|i| !hidden.contains(&i.rel_path));
    Ok(items)
}

/// What the agent needs to draft: all summaries, the existing notes for the scope and their
/// paths. A note `search::expose` hides from MCP is left out.
pub fn done_reply(
    brain: &Brain,
    scope: &Scope,
    repo: Option<&Path>,
    summaries: &[(String, usize, String)],
) -> Result<Value> {
    let items = match scope {
        Scope::Review => review_items(brain)?,
        _ => Vec::new(),
    };
    let (bodies, dirs): (Vec<String>, Vec<String>) = match scope {
        Scope::Me => (
            vec!["ME.md".into(), "me/Patterns.md".into()],
            vec!["me/".into()],
        ),
        Scope::Project(p) => (
            vec![format!("projects/{p}/BRIEF.md")],
            vec![
                format!("projects/{p}/decisions/"),
                format!("projects/{p}/work-log/"),
            ],
        ),
        Scope::Review => (
            items.iter().map(|i| i.rel_path.clone()).collect(),
            Vec::new(),
        ),
    };
    let mut notes = Map::new();
    let mut paths = Vec::new();
    for n in brain.notes()? {
        let in_dir = dirs.iter().any(|d| n.rel_path.starts_with(d));
        if !in_dir && !bodies.contains(&n.rel_path) {
            continue;
        }
        // A note that cannot be read is skipped like a hidden one, so one bad file blocks nothing
        // and no path of it reaches the agent.
        let Ok(text) = std::fs::read_to_string(&n.abs_path) else {
            continue;
        };
        let note = Note::parse(&n.rel_path, &text);
        if !search::expose(&note, Surface::Mcp) {
            continue;
        }
        if bodies.contains(&n.rel_path) {
            notes.insert(n.rel_path.clone(), Value::String(note.body));
        }
        if in_dir {
            paths.push(n.rel_path);
        }
    }
    let mut reply = json!({
        "done": true,
        "summaries": summaries_json(summaries),
        "notes": notes,
        "paths": paths,
        "repo": repo.map(crate::config::plain_path),
    });
    if *scope == Scope::Review {
        reply["items"] = json!(items);
    }
    Ok(reply)
}
