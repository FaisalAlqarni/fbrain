//! Cuts sources into chunks and caches the summary of each chunk by content.

use super::{Item, Source, SourceKind};
use crate::config;
use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

/// Instructions for summarising one chunk.
pub const SUMMARISE: &str = include_str!("summarise.md");

#[derive(Debug, Clone)]
pub struct Chunk {
    pub source: String,
    /// 1-based within the source.
    pub n: usize,
    pub of: usize,
    pub text: String,
}

/// The header and text of one item as a chunk holds it.
fn render(i: &Item) -> (String, String) {
    let head = if i.at.is_empty() {
        format!("[{}]\n", i.r#ref)
    } else {
        format!("[{} {}]\n", i.r#ref, i.at)
    };
    let item = format!("{head}{}\n\n", i.text);
    (head, item)
}

/// The items of `s` in chunking order. `gh` lists newest first and session files come in path
/// order, so those two are sorted by date and ref: a new item then lands in the last chunk and
/// the cached summaries before it stay valid. Git is already oldest first, and docs keep their
/// reading order.
fn ordered(s: &Source) -> Vec<&Item> {
    let mut v: Vec<&Item> = s.items.iter().collect();
    if matches!(s.kind, SourceKind::Github | SourceKind::Sessions) {
        v.sort_by(|a, b| (&a.at, &a.r#ref).cmp(&(&b.at, &b.r#ref)));
    }
    v
}

/// Adds ` (<n> items cut to fit a chunk)` to the label of each source that has items too long
/// for a chunk of `chunk_tokens`.
pub fn note_cuts(sources: &mut [Source], chunk_tokens: usize) {
    let max = chunk_tokens * 4;
    for s in sources {
        let n = s
            .items
            .iter()
            .filter(|i| render(i).1.chars().count() > max)
            .count();
        if n > 0 {
            s.label
                .push_str(&format!(" ({n} items cut to fit a chunk)"));
        }
    }
}

/// Each source in item order, items packed whole into chunks of at most `chunk_tokens * 4`
/// characters. An item over the limit is its own chunk, cut and marked.
pub fn chunks(sources: &[Source], chunk_tokens: usize) -> Vec<Chunk> {
    let max = chunk_tokens * 4;
    let mut out = Vec::new();
    for s in sources {
        let mut texts: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut cur_len = 0;
        for i in ordered(s) {
            let (head, item) = render(i);
            let len = item.chars().count();
            if len > max {
                if !cur.is_empty() {
                    texts.push(std::mem::take(&mut cur));
                    cur_len = 0;
                }
                let keep = max.saturating_sub(head.chars().count());
                let body: String = i.text.chars().take(keep).collect();
                texts.push(format!("{head}{body} [truncated]"));
                continue;
            }
            if cur_len + len > max {
                texts.push(std::mem::take(&mut cur));
                cur_len = 0;
            }
            cur.push_str(&item);
            cur_len += len;
        }
        if !cur.is_empty() {
            texts.push(cur);
        }
        let of = texts.len();
        out.extend(texts.into_iter().enumerate().map(|(k, text)| Chunk {
            source: s.id.clone(),
            n: k + 1,
            of,
            text,
        }));
    }
    out
}

/// Summaries on disk, one JSON file per key under `<cache_dir>/onboard`.
pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    pub fn open() -> Result<Cache> {
        Ok(Cache {
            dir: config::cache_dir()?.join("onboard"),
        })
    }

    /// Hex sha256 of the chunk text, the model label and the instructions. Hex only, so no
    /// part of the chunk reaches a file name.
    pub fn key(chunk: &Chunk, model: &str) -> String {
        let mut h = Sha256::new();
        for part in [chunk.text.as_str(), model, SUMMARISE] {
            h.update(part.as_bytes());
            h.update([0]);
        }
        let d = h.finalize();
        d.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn get(&self, key: &str) -> Option<String> {
        let text = std::fs::read_to_string(self.dir.join(format!("{key}.json"))).ok()?;
        let v: serde_json::Value = serde_json::from_str(&text).ok()?;
        // A blank summary (an older cache may hold one) is no summary.
        v["summary"]
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .map(str::to_string)
    }

    /// The folder holds summaries of the owner's messages, so on Unix only the owner may enter it.
    fn create_dir(&self) -> Result<()> {
        if let Some(parent) = self.dir.parent() {
            std::fs::create_dir_all(parent)?;
        }
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        match b.create(&self.dir) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e.into()),
            _ => Ok(()),
        }
    }

    pub fn put(&self, key: &str, chunk: &Chunk, summary: &str) -> Result<()> {
        self.create_dir()?;
        let file = self.dir.join(format!("{key}.json"));
        let tmp = self.dir.join(format!(".{key}.{}.tmp", std::process::id()));
        let body = serde_json::json!({"summary": summary, "source": chunk.source});
        std::fs::write(&tmp, body.to_string())?;
        std::fs::rename(&tmp, &file).with_context(|| format!("cannot write {}", file.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onboard::{Item, SourceKind};

    fn source(items: &[(&str, &str)]) -> Source {
        Source {
            id: "git:p".into(),
            kind: SourceKind::Git,
            label: String::new(),
            items: items
                .iter()
                .map(|(r, t)| Item {
                    at: String::new(),
                    r#ref: r.to_string(),
                    text: t.to_string(),
                })
                .collect(),
        }
    }

    #[test]
    fn items_pack_into_chunks_without_splitting() {
        let s = source(&[
            ("r1", &"a".repeat(10)),
            ("r2", &"b".repeat(10)),
            ("r3", &"c".repeat(10)),
        ]);
        let c = chunks(&[s], 9);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].text, "[r1]\naaaaaaaaaa\n\n[r2]\nbbbbbbbbbb\n\n");
        assert_eq!(c[1].text, "[r3]\ncccccccccc\n\n");
        assert_eq!((c[0].n, c[0].of, c[1].n, c[1].of), (1, 2, 2, 2));
    }

    #[test]
    fn an_item_over_the_limit_is_cut_and_marked() {
        let c = chunks(&[source(&[("r1", &"x".repeat(100))])], 5);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].text, format!("[r1]\n{} [truncated]", "x".repeat(15)));
    }

    #[test]
    fn a_source_without_items_gives_no_chunk() {
        assert!(chunks(&[source(&[])], 9).is_empty());
    }

    #[test]
    fn the_date_goes_in_the_header() {
        let mut s = source(&[("r1", "t")]);
        s.items[0].at = "2026-01-02".into();
        assert_eq!(chunks(&[s], 100)[0].text, "[r1 2026-01-02]\nt\n\n");
    }

    fn dated(kind: SourceKind, items: &[(&str, &str)]) -> Source {
        let mut s = source(&[]);
        s.kind = kind;
        s.items = items
            .iter()
            .map(|(at, r)| Item {
                at: at.to_string(),
                r#ref: r.to_string(),
                text: "t".repeat(10),
            })
            .collect();
        s
    }

    fn as_refs(v: &[(String, String)]) -> Vec<(&str, &str)> {
        v.iter().map(|(a, r)| (a.as_str(), r.as_str())).collect()
    }

    #[test]
    fn a_newer_item_pages_only_the_last_chunk() {
        // `gh` lists newest first; the chunks must not depend on that order.
        for kind in [SourceKind::Github, SourceKind::Sessions] {
            let days = ["06", "05", "04", "03", "02", "01"];
            let old: Vec<(String, String)> = days
                .iter()
                .map(|d| (format!("2026-01-{d}"), format!("r{d}")))
                .collect();
            let before = chunks(&[dated(kind, &as_refs(&old))], 15);
            let mut newer = vec![("2026-02-01".to_string(), "r99".to_string())];
            newer.extend(old.clone());
            let after = chunks(&[dated(kind, &as_refs(&newer))], 15);
            assert_eq!(before.len(), 3);
            assert_eq!(after.len(), 4);
            for i in 0..3 {
                assert_eq!(before[i].text, after[i].text, "{kind:?} chunk {i}");
            }
        }
    }

    #[test]
    fn a_blank_cached_summary_is_a_miss() {
        let dir = std::env::temp_dir().join(format!("fbrain-chunk-{}", std::process::id()));
        let cache = Cache { dir: dir.clone() };
        let c = Chunk {
            source: "git:p".into(),
            n: 1,
            of: 1,
            text: "t".into(),
        };
        cache.put("k1", &c, "  \n").unwrap();
        assert_eq!(cache.get("k1"), None);
        cache.put("k2", &c, "fine").unwrap();
        assert_eq!(cache.get("k2").as_deref(), Some("fine"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
