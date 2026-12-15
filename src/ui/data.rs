//! What the pages read from the brain. Every function takes the session's `Surface`, so a
//! non-owner session never counts, names or shows a private note.

use crate::auto;
use crate::brain::Brain;
use crate::index::Index;
use crate::proposals;
use crate::search::{self, Surface};
use std::path::Path;

/// The note at `rel` may be shown to `surface`. A path that is not a plain relative path inside
/// the brain, or a note that cannot be read, is shown only to the owner's surface.
fn exposed(brain: &Brain, rel: &str, surface: Surface) -> bool {
    if surface == Surface::Private {
        return true;
    }
    let plain = !rel.is_empty()
        && !rel.starts_with(['/', '\\'])
        && !rel.contains(':')
        && !rel.split(['/', '\\']).any(|part| part == "..");
    if !plain {
        return false;
    }
    match proposals::note_at(brain, rel) {
        Ok(note) => search::expose(&note, surface),
        // A note that does not exist yet (an add) has nothing private in it.
        Err(_) => !brain.path.join(rel).exists(),
    }
}

/// Pending proposals this surface may know about, or `None` if the inbox cannot be read.
pub fn inbox_count(brain: &Brain, surface: Surface) -> Option<usize> {
    let (list, _skipped) = proposals::list_with_skipped(brain).ok()?;
    Some(
        list.iter()
            .filter(|p| {
                exposed(brain, &p.input.target, surface)
                    && p.input
                        .supersedes
                        .as_deref()
                        .is_none_or(|s| exposed(brain, s, surface))
            })
            .count(),
    )
}

/// Auto-approved changes that can still be undone and this surface may know about.
pub fn auto_count(brain: &Brain, surface: Surface) -> Option<usize> {
    let entries = auto::digest(brain).ok()?;
    Some(
        entries
            .iter()
            .filter(|e| exposed(brain, &e.path, surface))
            .count(),
    )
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
