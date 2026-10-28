//! One onboarding run: the chunks, how far the agent has got, and the summaries so far.

use super::chunk::{Cache, Chunk};
use super::{Scope, SUMMARISE};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

/// Chunk size when nothing overrides it.
const DEFAULT_CHUNK_TOKENS: usize = 8000;

/// `FBRAIN_TEST_CHUNK_TOKENS` when set and above zero, else 8000.
pub fn chunk_tokens() -> usize {
    std::env::var("FBRAIN_TEST_CHUNK_TOKENS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0)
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

    fn cursor(&self) -> String {
        format!("{}:{}", self.nonce, self.next)
    }

    /// The pending chunk, or all summaries when none is left.
    pub fn reply(&self, first: bool) -> Result<Value> {
        let Some(c) = self.chunks.get(self.next) else {
            let all: Vec<Value> = self
                .summaries
                .iter()
                .map(|(source, n, summary)| json!({"source": source, "n": n, "summary": summary}))
                .collect();
            return Ok(json!({"done": true, "summaries": all}));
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
