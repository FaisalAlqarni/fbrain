//! The owner's typed messages from Claude Code and Codex session logs.

use super::{redact, Item, Source, SourceKind};
use crate::config::norm;
use crate::harness::{claude_code, codex};
use crate::interview;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Where a project's sessions may have run: its repo, its worktrees, and sibling dirs named
/// like the repo (removed worktrees such as `<repo>-wt-x` are gone from the git list).
struct Scope {
    roots: Vec<String>,
    parent: String,
    name: String,
}

impl Scope {
    fn new(repo: &Path) -> Scope {
        let mut roots = vec![norm(&repo.to_string_lossy())];
        let listed = interview::git(repo, &["worktree", "list", "--porcelain"]).unwrap_or_default();
        roots.extend(
            listed
                .lines()
                .filter_map(|l| l.strip_prefix("worktree "))
                .map(norm),
        );
        let me = roots[0].clone();
        let (parent, name) = me.rsplit_once('/').unwrap_or(("", &me));
        Scope {
            parent: parent.to_string(),
            name: name.to_string(),
            roots,
        }
    }

    fn holds(&self, cwd: &str) -> bool {
        let cwd = norm(cwd);
        let under =
            |root: &str| cwd == root || cwd.strip_prefix(root).is_some_and(|r| r.starts_with('/'));
        self.roots.iter().any(|r| under(r))
            || cwd
                .strip_prefix(&self.parent)
                .and_then(|r| r.strip_prefix('/'))
                .is_some_and(|r| r.starts_with(&self.name))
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
    unreadable: usize,
}

fn jsonl_files(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .map(|e| e.into_path())
        .collect();
    v.sort();
    v
}

/// The parsed lines of `path`; a line that is not JSON adds to `bad`.
fn lines(path: &Path, bad: &mut usize) -> Vec<Value> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
        .filter_map(|l| {
            let v = serde_json::from_slice(l).ok();
            *bad += v.is_none() as usize;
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
    if text.is_empty() || text.starts_with('<') {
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
    for f in jsonl_files(root) {
        for line in lines(&f, &mut found.unreadable) {
            if let Some(m) = claude_text(&line)
                .and_then(|t| message(s(&line, "cwd"), s(&line, "sessionId"), "claude", &line, &t))
            {
                found.claude.push(m);
            }
        }
    }
}

fn read_codex(found: &mut Found, root: &Path) {
    for f in jsonl_files(root) {
        let (mut cwd, mut id) = (String::new(), String::new());
        for line in lines(&f, &mut found.unreadable) {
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
    if let Ok(p) = claude_code::settings_path() {
        read_claude(&mut found, &p.with_file_name("projects"));
    }
    if let Ok(p) = codex::hooks_path() {
        read_codex(&mut found, &p.with_file_name("sessions"));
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
    if found.unreadable > 0 {
        label.push_str(&format!(" (skipped {} unreadable lines)", found.unreadable));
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
