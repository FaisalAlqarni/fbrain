//! Pull requests and issues of a repo, read through the `gh` CLI.

use super::{redact, Item, Source, SourceKind};
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// `--limit` of each list; a list this long may have been cut.
const LIMIT: usize = 1000;
const TIMEOUT: Duration = Duration::from_secs(20);

/// The `gh` executable on PATH. On Windows it is `gh.exe` or an npm-style `gh.cmd`.
fn find_cli() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["gh.exe", "gh.cmd"]
    } else {
        &["gh"]
    };
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|p| p.is_file())
}

/// Why a `gh` call failed; `exited` is true when it ran and returned a nonzero status.
struct Fail {
    exited: bool,
    why: String,
}

fn fail(why: impl ToString) -> Fail {
    Fail {
        exited: false,
        why: why.to_string(),
    }
}

fn drain(r: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(mut r) = r {
            let _ = r.read_to_end(&mut b);
        }
        String::from_utf8_lossy(&b).into_owned()
    })
}

/// Runs `gh args` in `repo`: stdout on exit 0, else the reason.
fn gh(cli: &Path, repo: &Path, args: &[&str]) -> Result<String, Fail> {
    let mut child = Command::new(cli)
        .args(args)
        .current_dir(repo)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| fail(format!("cannot run gh: {e}")))?;
    // Drain both pipes on threads so a large listing cannot fill a pipe and stall the child.
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fail(format!("timed out after {}s", TIMEOUT.as_secs())));
            }
            Err(e) => return Err(fail(e)),
        }
    };
    let (out, err) = (
        out.join().unwrap_or_default(),
        err.join().unwrap_or_default(),
    );
    if status.success() {
        Ok(out)
    } else {
        let first = err.lines().next().unwrap_or_default().trim();
        Err(Fail {
            exited: true,
            why: if first.is_empty() {
                status.to_string()
            } else {
                first.to_string()
            },
        })
    }
}

fn items(json: &str, prefix: &str) -> Result<Vec<Item>, String> {
    let list: Vec<Value> = serde_json::from_str(json).map_err(|_| "unreadable output")?;
    let field = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
    Ok(list
        .iter()
        .map(|v| Item {
            at: field(v, "createdAt").chars().take(10).collect(),
            r#ref: format!("{prefix} #{}", v["number"]),
            text: redact(&format!("{}\n\n{}", field(v, "title"), field(v, "body"))),
        })
        .collect())
}

fn skipped(id: String, why: &str) -> Source {
    Source {
        id,
        kind: SourceKind::Github,
        label: format!("GitHub: skipped ({})", redact(why)),
        items: Vec::new(),
    }
}

/// PRs, then issues, of the repo; a source with zero items and the reason when `gh` cannot be used.
pub fn source(id: String, repo: &Path) -> Source {
    let Some(cli) = find_cli() else {
        return skipped(id, "gh not installed");
    };
    match gh(&cli, repo, &["auth", "status"]) {
        Err(Fail { exited: true, .. }) => return skipped(id, "gh not logged in"),
        Err(f) => return skipped(id, &format!("gh failed: {}", f.why)),
        Ok(_) => {}
    }
    let list = |kind: &str, prefix: &str| -> Result<Vec<Item>, Fail> {
        let out = gh(
            &cli,
            repo,
            &[
                kind,
                "list",
                "--state",
                "all",
                "--limit",
                "1000",
                "--json",
                "number,title,body,createdAt",
            ],
        )?;
        items(&out, prefix).map_err(fail)
    };
    match (list("pr", "PR"), list("issue", "issue")) {
        (Ok(mut prs), Ok(issues)) => {
            let mut label = format!(
                "GitHub PRs and issues ({} PRs, {} issues)",
                prs.len(),
                issues.len()
            );
            if prs.len() == LIMIT || issues.len() == LIMIT {
                label.push_str(&format!(" (capped at {LIMIT})"));
            }
            prs.extend(issues);
            Source {
                id,
                kind: SourceKind::Github,
                label,
                items: prs,
            }
        }
        (Err(f), _) | (_, Err(f)) => skipped(id, &format!("gh failed: {}", f.why)),
    }
}
