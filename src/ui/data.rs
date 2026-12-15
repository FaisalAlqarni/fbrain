//! What the pages read from the brain.

use crate::auto;
use crate::brain::Brain;
use crate::index::Index;
use crate::note::{stem, Note};
use crate::proposals::{self, Proposal};
use std::path::Path;

/// Pending proposals, including inbox files that cannot be read as one (they can still be
/// rejected), or `None` if the inbox cannot be read.
pub fn inbox_count(brain: &Brain) -> Option<usize> {
    let (list, skipped) = proposals::list_with_skipped(brain).ok()?;
    Some(list.len() + skipped.len())
}

/// Auto-approved changes that can still be undone.
pub fn auto_count(brain: &Brain) -> Option<usize> {
    Some(auto::digest(brain).ok()?.len())
}

/// "index: 2 min ago", from the age of the index cache.
pub fn index_status(brain: &Brain, cache_dir: &Path) -> String {
    match Index::cache_age_s(brain, cache_dir) {
        None => "index: not built".to_string(),
        Some(s) if s < 60 => "index: just now".to_string(),
        Some(s) if s < 3600 => format!("index: {} min ago", s / 60),
        Some(s) if s < 86400 => format!("index: {} h ago", s / 3600),
        Some(s) => format!("index: {} d ago", s / 86400),
    }
}

/// One inbox file: a proposal, or a file that is not one.
pub enum Queued {
    Ready(Box<Proposal>),
    Unreadable { id: String, reason: String },
}

impl Queued {
    pub fn id(&self) -> &str {
        match self {
            Queued::Ready(p) => &p.id,
            Queued::Unreadable { id, .. } => id,
        }
    }
}

/// Everything in the inbox, oldest first (the ids start with the time they were written).
pub fn queue(brain: &Brain) -> anyhow::Result<Vec<Queued>> {
    let (list, skipped) = proposals::list_with_skipped(brain)?;
    let mut out: Vec<Queued> = list
        .into_iter()
        .map(|p| Queued::Ready(Box::new(p)))
        .collect();
    for (name, reason) in skipped {
        let id = name.strip_suffix(".md").unwrap_or(&name).to_string();
        out.push(Queued::Unreadable { id, reason });
    }
    out.sort_by(|a, b| a.id().cmp(b.id()));
    Ok(out)
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The civil date `(year, month, day)` of a day count since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `2026-12-15` for a time in seconds since the epoch (UTC).
pub fn utc_date(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(86400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// `14:02` for a time in seconds since the epoch (UTC).
pub fn utc_time(secs: i64) -> String {
    let s = secs.rem_euclid(86400);
    format!("{:02}:{:02}", s / 3600, s % 3600 / 60)
}

/// The time a proposal was written, from the `yyyymmddThhmmssZ` its id starts with.
pub fn stamp_of(id: &str) -> Option<i64> {
    let s = id.get(..16)?;
    let b = s.as_bytes();
    if b[8] != b'T' || b[15] != b'Z' {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> {
        let t = &s[a..z];
        t.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| t.parse().ok())?
    };
    let (y, mo, d) = (num(0, 4)?, num(4, 6)?, num(6, 8)?);
    let (h, mi, se) = (num(9, 11)?, num(11, 13)?, num(13, 15)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    Some(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se)
}

/// How long ago, in the fewest words.
pub fn age_text(secs: i64) -> String {
    match secs {
        s if s < 60 => "now".to_string(),
        s if s < 3600 => format!("{} min", s / 60),
        s if s < 86400 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86400),
    }
}

/// When a proposal was written: its id's time, else its file's modification time.
pub fn proposed_at(brain: &Brain, id: &str) -> Option<i64> {
    stamp_of(id).or_else(|| {
        std::fs::metadata(brain.path.join("inbox").join(format!("{id}.md")))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
    })
}

/// The similarity from which a match is called strong: the score above which automatic approval
/// leaves a proposal for the owner.
pub fn strong_score(brain: &Brain) -> f32 {
    brain.config.auto_approve.as_ref().map_or_else(
        || crate::config::AutoApprove::default().max_conflict_score,
        |a| a.max_conflict_score,
    )
}

/// Whether git has a commit touching `rel` made after `since` (seconds since the epoch). False
/// when the brain is not in git or the history cannot be read.
pub fn changed_since(brain: &Brain, rel: &str, since: i64) -> bool {
    if !matches!(brain.git_unavailable(), Ok(None)) {
        return false;
    }
    brain
        .git_run(&["log", "-1", "--format=%ct"], &[rel.to_string()])
        .ok()
        .and_then(|o| o.trim().parse::<i64>().ok())
        .is_some_and(|t| t > since)
}

/// One commit that touched a note.
pub struct Version {
    pub sha: String,
    pub at: i64,
    pub subject: String,
}

/// The commits that touched `rel`, newest first; `None` when the brain is not in git.
pub fn history(brain: &Brain, rel: &str) -> Option<Vec<Version>> {
    if !matches!(brain.git_unavailable(), Ok(None)) {
        return None;
    }
    let out = match brain.git_run(&["log", "--format=%H%x1f%ct%x1f%s"], &[rel.to_string()]) {
        Ok(o) => o,
        Err(e) if e.to_string().contains("does not have any commits") => return Some(Vec::new()),
        Err(_) => return None,
    };
    Some(
        out.lines()
            .filter_map(|l| {
                let mut f = l.splitn(3, '\u{1f}');
                Some(Version {
                    sha: f.next()?.to_string(),
                    at: f.next()?.parse().ok()?,
                    subject: f.next().unwrap_or("").to_string(),
                })
            })
            .collect(),
    )
}

/// The text of `rel` as it was in commit `sha` (a full hex id from `history`).
pub fn version_text(brain: &Brain, sha: &str, rel: &str) -> Option<String> {
    if sha.len() < 7 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    brain.git_run(&["show", &format!("{sha}:{rel}")], &[]).ok()
}

/// A note by a path that came from a file nobody checked: the path must pass the same rules
/// every write uses (inside the brain, a note, no way out through a link).
pub fn note(brain: &Brain, raw: &str) -> Option<Note> {
    let rel = proposals::note_target(brain, raw, "note").ok()?;
    proposals::note_at(brain, &rel).ok()
}

/// The note a proposal's target path names, if it exists and can be read.
pub fn target_note(brain: &Brain, p: &Proposal) -> Option<Note> {
    note(brain, &p.input.target)
}

/// A short name for what a proposal is about: its first heading, else the target note's title,
/// else the file name.
pub fn title_of(brain: &Brain, p: &Proposal) -> String {
    let heading = p
        .input
        .body
        .lines()
        .find_map(|l| l.strip_prefix("# "))
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    heading
        .or_else(|| target_note(brain, p).map(|n| n.title))
        .unwrap_or_else(|| stem(&p.input.target))
}

/// Whether the proposal is about a private note: its target, or one of the notes it resembles.
pub fn touches_private(brain: &Brain, p: &Proposal) -> bool {
    target_note(brain, p).is_some_and(|n| n.is_private())
        || p.conflicts
            .iter()
            .any(|c| note(brain, &c.rel_path).is_some_and(|n| n.is_private()))
}

/// A note found by a search.
pub struct Found {
    pub rel_path: String,
    pub title: String,
    pub status: crate::note::Status,
    /// The heading the matching chunk sits under; empty for an unsplit note.
    pub heading: String,
    pub snippet: String,
    pub score: f32,
    pub private: bool,
}

/// The hits, and why meaning-based search was not used when it was not.
pub struct Searched {
    pub found: Vec<Found>,
    pub off: Option<String>,
}

/// The CLI's search (the resident process when the model is there, else keywords), for the
/// owner: private notes included, marked. Inbox files are not notes and are left out.
pub fn search_with(
    brain: &Brain,
    cache_dir: &Path,
    text: &str,
    filter: crate::search::Filter,
) -> anyhow::Result<Searched> {
    use crate::search::{self, Query, Surface};
    if crate::index::text::tokenize(text).is_empty() {
        return Ok(Searched {
            found: Vec::new(),
            off: None,
        });
    }
    let mut q = Query::new(text, filter);
    q.surface = Surface::Private;
    q.k = 8;
    q.budget_tokens = crate::config::token_budget(Some(brain));
    let (hits, off) = match crate::cli::through_server(brain, |c| c.search(&brain.path, &q))? {
        Ok(h) => (h, None),
        Err(why) => {
            let index = Index::load_or_build(brain, cache_dir, false, None)?;
            (search::search(&index, &q, None)?, Some(why))
        }
    };
    let found = hits
        .into_iter()
        .filter(|h| !h.rel_path.starts_with("inbox/"))
        .map(|h| Found {
            private: note(brain, &h.rel_path).is_some_and(|n| n.is_private()),
            rel_path: h.rel_path,
            title: h.title,
            status: h.status,
            heading: h.heading_path,
            snippet: h.snippet,
            score: h.score,
        })
        .collect();
    Ok(Searched { found, off })
}

/// `search_with` for a plain query.
pub fn search(brain: &Brain, cache_dir: &Path, text: &str) -> anyhow::Result<Vec<Found>> {
    Ok(search_with(brain, cache_dir, text, Default::default())?.found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_carry_their_time() {
        assert_eq!(stamp_of("20261215T140200Z-notes"), Some(1_797_343_320));
        assert_eq!(stamp_of("19700101T000000Z-x"), Some(0));
        for bad in [
            "x",
            "2026-12-15",
            "20261315T140200Z-x",
            "20261215T250000Z-x",
        ] {
            assert_eq!(stamp_of(bad), None, "{bad}");
        }
        // Not a char boundary, not a panic.
        assert_eq!(stamp_of("ééééééééé"), None);
    }

    #[test]
    fn dates_round_trip() {
        for secs in [0, 1_797_343_320, 951_782_400, 4_102_444_800] {
            let d = utc_date(secs);
            let (y, m, dd) = (
                d[..4].parse().unwrap(),
                d[5..7].parse().unwrap(),
                d[8..].parse().unwrap(),
            );
            assert_eq!(
                days_from_civil(y, m, dd) * 86400,
                secs.div_euclid(86400) * 86400
            );
        }
        assert_eq!(utc_date(1_797_343_320), "2026-12-15");
        assert_eq!(utc_time(1_797_343_320), "14:02");
    }

    #[test]
    fn ages_are_short() {
        assert_eq!(age_text(5), "now");
        assert_eq!(age_text(300), "5 min");
        assert_eq!(age_text(7200), "2 h");
        assert_eq!(age_text(3 * 86400 + 5), "3 d");
    }
}
