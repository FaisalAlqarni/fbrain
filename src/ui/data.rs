//! What the pages read from the brain.

use crate::auto;
use crate::brain::Brain;
use crate::index::Index;
use crate::proposals;
use std::path::Path;

/// Pending proposals, or `None` if the inbox cannot be read.
pub fn inbox_count(brain: &Brain) -> Option<usize> {
    let (list, _skipped) = proposals::list_with_skipped(brain).ok()?;
    Some(list.len())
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
