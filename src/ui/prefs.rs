//! The UI's own preferences. They live in fbrain's cache folder, never in the brain: a theme is
//! not knowledge and must not become a commit.

use anyhow::{Context, Result};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    pub fn parse(s: &str) -> Option<Theme> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }
}

const FILE: &str = "ui-theme";

/// The saved theme; anything unreadable counts as "system".
pub fn load(dir: &Path) -> Theme {
    std::fs::read_to_string(dir.join(FILE))
        .ok()
        .and_then(|s| Theme::parse(s.trim()))
        .unwrap_or_default()
}

pub fn save(dir: &Path, theme: Theme) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    std::fs::write(dir.join(FILE), theme.as_str()).context("cannot save the theme")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_defaults_to_system() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(load(tmp.path()), Theme::System);
        for t in Theme::ALL {
            save(tmp.path(), t).unwrap();
            assert_eq!(load(tmp.path()), t);
        }
        std::fs::write(tmp.path().join(FILE), "purple").unwrap();
        assert_eq!(load(tmp.path()), Theme::System);
    }

    #[test]
    fn parse_rejects_anything_else() {
        assert_eq!(Theme::parse("dark"), Some(Theme::Dark));
        assert_eq!(Theme::parse("Dark"), None);
        assert_eq!(Theme::parse(""), None);
    }
}
