//! Collects the docs and git history of a project as redacted items.

use super::{redact, Scope};
use crate::brain::Brain;
use crate::interview::{self, ReviewItem, CONTEXT_NAMES, README_NAMES, SKIP_DIRS};
use anyhow::{Context, Result};
use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Characters kept from one docs file.
const DOC_CHARS: usize = 20_000;
/// Bytes read from one docs file; enough for `DOC_CHARS` of any text.
const DOC_BYTES: u64 = 4 * DOC_CHARS as u64;
/// Paths listed for one commit.
const FILES_MAX: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Docs,
    Git,
    Sessions,
    Github,
}

/// One piece of text from a source. `at` is `YYYY-MM-DD` or empty.
#[derive(Debug, Clone)]
pub struct Item {
    pub at: String,
    pub r#ref: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Source {
    pub id: String,
    pub kind: SourceKind,
    pub label: String,
    pub items: Vec<Item>,
}

impl Source {
    pub fn bytes(&self) -> usize {
        self.items.iter().map(|i| i.text.len()).sum()
    }
}

/// The README, the markdown files under `docs/` and the agent context files of `repo`, one
/// item each. A symlink is skipped, never followed.
fn docs(project: &str, repo: &Path) -> Source {
    let read = |rel: &str| -> Option<Item> {
        let path = repo.join(rel);
        // A symlink anywhere in the path could lead outside the repo; `repo` is canonical.
        if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
            || !path.canonicalize().ok()?.starts_with(repo)
        {
            return None;
        }
        let mut buf = Vec::new();
        std::fs::File::open(&path)
            .ok()?
            .take(DOC_BYTES)
            .read_to_end(&mut buf)
            .ok()?;
        let text: String = String::from_utf8_lossy(&buf)
            .chars()
            .take(DOC_CHARS)
            .collect();
        Some(Item {
            at: String::new(),
            r#ref: rel.to_string(),
            text: redact(&text),
        })
    };
    let mut items: Vec<Item> = README_NAMES
        .iter()
        .find_map(|n| read(n))
        .into_iter()
        .collect();
    let mut guides: Vec<String> = ignore::WalkBuilder::new(repo.join("docs"))
        .require_git(false)
        .filter_entry(|e| {
            !e.file_name()
                .to_str()
                .is_some_and(|n| SKIP_DIRS.contains(&n))
        })
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .filter_map(|e| {
            e.path()
                .strip_prefix(repo)
                .ok()
                .map(|r| r.to_string_lossy().replace('\\', "/"))
        })
        .collect();
    guides.sort();
    let guides: Vec<Item> = guides.iter().filter_map(|g| read(g)).collect();
    let n = guides.len();
    items.extend(guides);
    items.extend(CONTEXT_NAMES.iter().filter_map(|c| read(c)));
    Source {
        id: format!("docs:{project}"),
        kind: SourceKind::Docs,
        label: format!("README and {n} docs files"),
        items,
    }
}

/// One item per commit, oldest first, so a new commit only changes the last item.
fn git_log(project: &str, repo: &Path, since: &str) -> Source {
    let log = interview::git(
        repo,
        &[
            "log",
            "--reverse",
            "--date=short",
            "--format=%x1e%h%x1f%ad%x1f%s%x1f%b%x1f",
            "--name-only",
        ],
    )
    .unwrap_or_default();
    let items: Vec<Item> = log
        .split('\x1e')
        .skip(1)
        .filter_map(|rec| {
            let mut f = rec.splitn(5, '\x1f');
            let (hash, at, subject, body, files) =
                (f.next()?, f.next()?, f.next()?, f.next()?, f.next()?);
            let files: Vec<&str> = files
                .lines()
                .filter(|l| !l.is_empty())
                .take(FILES_MAX)
                .collect();
            Some(Item {
                at: at.to_string(),
                r#ref: format!("commit {hash}"),
                text: redact(&format!(
                    "{}\n\n{}\n\nfiles: {}",
                    subject,
                    body.trim(),
                    files.join(", ")
                )),
            })
        })
        .filter(|i| i.at.as_str() >= since)
        .collect();
    let plain = repo.to_string_lossy();
    let plain = plain.strip_prefix(r"\\?\").unwrap_or(&plain);
    Source {
        id: format!("git:{project}"),
        kind: SourceKind::Git,
        label: format!("git log of {plain} ({} commits)", items.len()),
        items,
    }
}

/// Docs, git, then (for a single project) its sessions, then GitHub.
pub(crate) fn project_sources(project: &str, repo: &Path, sessions: bool) -> Result<Vec<Source>> {
    let repo = repo
        .canonicalize()
        .with_context(|| format!("cannot read repo {}", repo.display()))?;
    let mut out = vec![docs(project, &repo), git_log(project, &repo, "")];
    if sessions {
        out.push(super::sessions::source(
            format!("sessions:{project}"),
            Some(&repo),
        ));
    }
    out.push(super::github::source(format!("github:{project}"), &repo));
    Ok(out)
}

/// The earliest last-commit date among the review items under `projects/<p>/`, or `""` when
/// there is none, which keeps all history.
fn since(brain: &Brain, items: &[ReviewItem], p: &str) -> String {
    let dir = format!("projects/{p}/");
    let mut dates = Vec::new();
    for i in items.iter().filter(|i| i.rel_path.starts_with(&dir)) {
        // shortcut: a note whose date cannot be read is ignored, so its floor is lost.
        if let Ok(Some(c)) = brain.git_last_commit(&i.rel_path) {
            dates.push(c.date.chars().take(10).collect::<String>());
        }
    }
    dates.into_iter().min().unwrap_or_default()
}

/// Git, sessions and GitHub of each mapped project that has a review item, only from the day its review notes last
/// changed. Docs are not collected.
fn review_sources(brain: &Brain) -> Result<Vec<Source>> {
    let items = super::session::review_items(brain)?;
    let mut out = Vec::new();
    for (p, _) in &brain.config.projects.0 {
        // No review item, no history floor: the project has nothing to check against history.
        let dir = format!("projects/{p}/");
        if !items.iter().any(|i| i.rel_path.starts_with(&dir)) {
            continue;
        }
        let Some(repo) = interview::repo_for(brain, p, None) else {
            continue;
        };
        let repo = repo
            .canonicalize()
            .with_context(|| format!("cannot read repo {}", repo.display()))?;
        let floor = since(brain, &items, p);
        let mut sess = super::sessions::source(format!("sessions:{p}"), Some(&repo));
        sess.items.retain(|i| i.at.as_str() >= floor.as_str());
        let mut gh = super::github::source(format!("github:{p}"), &repo);
        gh.items.retain(|i| i.at.as_str() >= floor.as_str());
        out.extend([git_log(p, &repo, &floor), sess, gh]);
    }
    Ok(out)
}

/// The sources for `scope`: docs and git for one project (`repo`, else its mapped repo) or for
/// every project in the brain's map.
pub fn collect(brain: &Brain, scope: &Scope, repo: Option<&Path>) -> Result<Vec<Source>> {
    match scope {
        Scope::Review => review_sources(brain),
        Scope::Project(p) => {
            let repo: PathBuf = interview::repo_for(brain, p, repo).with_context(|| {
                format!("project {p} has no mapped repo; pass repo with the repo path")
            })?;
            project_sources(p, &repo, true)
        }
        Scope::Me => {
            let mut out = vec![super::sessions::source("sessions:all".into(), None)];
            for (p, _) in &brain.config.projects.0 {
                if let Some(repo) = interview::repo_for(brain, p, None) {
                    out.extend(project_sources(p, &repo, false)?);
                }
            }
            Ok(out)
        }
    }
}
