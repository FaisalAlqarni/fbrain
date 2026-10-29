//! The owner's typed messages from Claude Code and Codex session logs.

use super::{redact, Item, Source, SourceKind};
use crate::config::norm;
use crate::harness::{claude_code, codex};
use crate::interview;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Where a project's sessions may have run: its repo, its worktrees, and sibling dirs that are
/// worktrees of it. `worktrees_listed` is false when `git worktree list` failed.
struct Scope {
    repo: String,
    roots: Vec<String>,
    parent: String,
    name: String,
    worktrees_listed: bool,
    siblings: RefCell<HashMap<String, bool>>,
}

impl Scope {
    fn new(repo: &Path) -> Scope {
        let me = norm(&repo.to_string_lossy());
        let listed = interview::git(repo, &["worktree", "list", "--porcelain"]);
        let mut roots = vec![me.clone()];
        roots.extend(
            listed
                .iter()
                .flat_map(|l| l.lines())
                .filter_map(|l| l.strip_prefix("worktree "))
                .map(norm),
        );
        let (parent, name) = me.rsplit_once('/').unwrap_or(("", &me));
        Scope {
            parent: parent.to_string(),
            name: name.to_string(),
            repo: me.clone(),
            roots,
            worktrees_listed: listed.is_some(),
            siblings: RefCell::default(),
        }
    }

    /// A sibling dir named `seg`. One that exists counts when it is a worktree of the repo; one
    /// that is gone (a removed worktree) counts when it is named `<repo>-...`, `_` or `.`.
    // shortcut: a deleted unrelated dir named like `shop-site` still counts; drop the name rule
    // if the owner reports foreign sessions in a project's chunks.
    fn sibling(&self, seg: &str) -> bool {
        *self
            .siblings
            .borrow_mut()
            .entry(seg.to_string())
            .or_insert_with(|| {
                let dir = Path::new(&self.parent).join(seg);
                if dir.exists() {
                    return self.is_worktree_dir(&dir);
                }
                seg.strip_prefix(&self.name)
                    .is_some_and(|r| r.starts_with(['-', '_', '.']))
            })
    }

    /// Whether `dir/.git` is a file whose `gitdir:` line points under `<repo>/.git/worktrees/`.
    fn is_worktree_dir(&self, dir: &Path) -> bool {
        std::fs::read_to_string(dir.join(".git"))
            .ok()
            .and_then(|t| {
                t.lines()
                    .find_map(|l| l.strip_prefix("gitdir:").map(|g| norm(g.trim())))
            })
            .is_some_and(|g| g.starts_with(&format!("{}/.git/worktrees/", self.repo)))
    }

    fn holds(&self, cwd: &str) -> bool {
        let cwd = norm(cwd);
        let under =
            |root: &str| cwd == root || cwd.strip_prefix(root).is_some_and(|r| r.starts_with('/'));
        self.roots.iter().any(|r| under(r))
            || cwd
                .strip_prefix(&self.parent)
                .and_then(|r| r.strip_prefix('/'))
                .is_some_and(|r| self.sibling(r.split('/').next().unwrap_or_default()))
    }
}

struct Message {
    cwd: String,
    session: String,
    item: Item,
}

#[derive(Default)]
struct Found {
    claude: Vec<Message>,
    codex: Vec<Message>,
    /// Lines that are not JSON.
    unreadable: usize,
    /// Files that could not be read and folders that could not be walked.
    unreadable_files: usize,
}

/// The `.jsonl` files under `root`, sorted. A missing `root` is normal (no sessions yet) and
/// silent; a walk error adds to `bad`.
fn jsonl_files(root: &Path, bad: &mut usize) -> Vec<PathBuf> {
    if !root.exists() {
        return Vec::new();
    }
    let mut v = Vec::new();
    for e in ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .build()
    {
        match e {
            Ok(e) if e.file_type().is_some_and(|t| t.is_file()) => {
                if e.path().extension().is_some_and(|x| x == "jsonl") {
                    v.push(e.into_path());
                }
            }
            Ok(_) => {}
            Err(_) => *bad += 1,
        }
    }
    v.sort();
    v
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// The parsed lines of `path` that name `"user"` or `session_meta`; one of those that is not JSON
/// adds to `found.unreadable`, a file that
/// cannot be read to `found.unreadable_files`.
fn lines(path: &Path, found: &mut Found) -> Vec<Value> {
    let Ok(bytes) = std::fs::read(path) else {
        found.unreadable_files += 1;
        return Vec::new();
    };
    bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
        // Only owner lines and the Codex header matter; skip the rest before parsing them.
        .filter(|l| contains(l, b"\"user\"") || contains(l, b"session_meta"))
        .filter_map(|l| {
            let v = serde_json::from_slice(l).ok();
            found.unreadable += v.is_none() as usize;
            v
        })
        .collect()
}

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn flag(v: &Value, key: &str) -> bool {
    v[key].as_bool() == Some(true)
}

fn message(cwd: &str, session: &str, kind: &str, line: &Value, text: &str) -> Option<Message> {
    let text = text.trim();
    // Codex sends the AGENTS.md text as a user message; the owner did not type it.
    if text.is_empty()
        || text.starts_with('<')
        || (kind == "codex" && text.starts_with("# AGENTS.md"))
    {
        return None;
    }
    Some(Message {
        cwd: cwd.to_string(),
        session: session.to_string(),
        item: Item {
            at: head(s(line, "timestamp"), 10),
            r#ref: format!("{kind} session {}", head(session, 8)),
            text: redact(text),
        },
    })
}

fn claude_text(line: &Value) -> Option<String> {
    if s(line, "type") != "user"
        || [
            "isMeta",
            "isSidechain",
            "isCompactSummary",
            "isVisibleInTranscriptOnly",
        ]
        .iter()
        .any(|k| flag(line, k))
    {
        return None;
    }
    match &line["message"]["content"] {
        Value::String(t) => Some(t.clone()),
        Value::Array(parts) if parts.iter().all(|p| s(p, "type") == "text") => Some(
            parts
                .iter()
                .map(|p| s(p, "text"))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    }
}

fn read_claude(found: &mut Found, root: &Path) {
    for f in jsonl_files(root, &mut found.unreadable_files) {
        for line in lines(&f, found) {
            if let Some(m) = claude_text(&line)
                .and_then(|t| message(s(&line, "cwd"), s(&line, "sessionId"), "claude", &line, &t))
            {
                found.claude.push(m);
            }
        }
    }
}

fn read_codex(found: &mut Found, root: &Path) {
    for f in jsonl_files(root, &mut found.unreadable_files) {
        let (mut cwd, mut id) = (String::new(), String::new());
        for line in lines(&f, found) {
            let p = &line["payload"];
            match s(&line, "type") {
                "session_meta" => {
                    cwd = s(p, "cwd").to_string();
                    id = s(p, "id").to_string();
                }
                "response_item" if s(p, "type") == "message" && s(p, "role") == "user" => {
                    let text: Vec<&str> = p["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|c| s(c, "type") == "input_text")
                        .map(|c| s(c, "text"))
                        .collect();
                    if let Some(m) = message(&cwd, &id, "codex", &line, &text.join("\n")) {
                        found.codex.push(m);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Every owner message of every session when `repo` is `None`, else those of sessions that ran in
/// `repo` or one of its worktrees. Unreadable logs and lines are skipped, never an error.
pub fn source(id: String, repo: Option<&Path>) -> Source {
    let mut found = Found::default();
    let (mut no_claude, mut no_codex) = (false, false);
    match claude_code::settings_path() {
        Ok(p) => read_claude(&mut found, &p.with_file_name("projects")),
        Err(_) => no_claude = true,
    }
    match codex::hooks_path() {
        Ok(p) => read_codex(&mut found, &p.with_file_name("sessions")),
        Err(_) => no_codex = true,
    }
    let scope = repo.map(Scope::new);
    let keep = |m: &Message| scope.as_ref().is_none_or(|s| s.holds(&m.cwd));
    let sessions = |v: &[Message]| {
        v.iter()
            .filter(|m| keep(m))
            .map(|m| m.session.as_str())
            .collect::<HashSet<_>>()
            .len()
    };
    let (a, b) = (sessions(&found.claude), sessions(&found.codex));
    let mut label = format!("your messages in {a} Claude Code and {b} Codex sessions");
    let notes = [
        (
            found.unreadable,
            format!(" (skipped {} unreadable lines)", found.unreadable),
        ),
        (
            found.unreadable_files,
            format!(
                " (skipped {} unreadable files or folders)",
                found.unreadable_files
            ),
        ),
        (
            no_claude as usize,
            " (Claude Code session dir not found)".into(),
        ),
        (no_codex as usize, " (Codex session dir not found)".into()),
        (
            scope.as_ref().is_some_and(|s| !s.worktrees_listed) as usize,
            " (worktree list unavailable)".into(),
        ),
    ];
    for (n, text) in notes {
        if n > 0 {
            label.push_str(&text);
        }
    }
    let items = found
        .claude
        .into_iter()
        .chain(found.codex)
        .filter(|m| keep(m))
        .map(|m| m.item)
        .collect();
    Source {
        id,
        kind: SourceKind::Sessions,
        label,
        items,
    }
}
