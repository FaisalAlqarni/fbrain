//! `onboard` over MCP stdio: owner messages from session logs, and GitHub through `gh`.
mod common;

#[cfg(unix)]
use common::write_gh_stub;
use common::{claude_user, git, write_claude_log, write_codex_log, Mcp, Sandbox};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn client(sb: &Sandbox) -> Mcp {
    let mut c = Mcp::spawn(
        sb,
        &sb.fixture_brain("basic"),
        &[("FBRAIN_TEST_CHUNK_TOKENS", "100000")],
    );
    c.initialize("test-client");
    c
}

fn repo(sb: &Sandbox) -> PathBuf {
    let r = sb.root.join("shop");
    fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q"]);
    r
}

fn list(c: &mut Mcp, scope: &str, r: &Path) -> Value {
    c.ok("onboard", json!({"scope": scope, "repo": r}))
}

fn source<'a>(v: &'a Value, id: &str) -> &'a Value {
    v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("no source {id} in {v}"))
}

fn chunk_text(c: &mut Mcp, r: &Path, id: &str) -> String {
    let v = c.ok(
        "onboard",
        json!({"scope": "shop", "repo": r, "consent": [id]}),
    );
    v["chunk"]["text"].as_str().unwrap_or_default().to_string()
}

fn path(p: &Path) -> String {
    p.to_str().unwrap().to_string()
}

/// Owner messages in the repo, in a worktree of it and elsewhere, plus every line shape that
/// must be dropped.
fn claude_fixture(sb: &Sandbox, r: &Path) {
    let repo_s = path(r);
    let wt = path(&r.join(".worktrees/x"));
    let other = path(&sb.root.join("elsewhere"));
    let mut lines = vec![
        claude_user(&repo_s, "aaaaaaaa-1", "use tabs"),
        claude_user(&wt, "aaaaaaaa-1", "keep it small"),
        claude_user(&other, "bbbbbbbb-2", "other repo note"),
    ];
    for (extra, text) in [
        (json!({"isMeta": true}), "meta text"),
        (json!({"isSidechain": true}), "subagent prompt"),
    ] {
        let mut v: Value = serde_json::from_str(&claude_user(&repo_s, "aaaaaaaa-1", text)).unwrap();
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        lines.push(v.to_string());
    }
    lines.push(
        json!({"type": "assistant", "cwd": repo_s, "sessionId": "aaaaaaaa-1",
               "message": {"role": "assistant", "content": [{"type": "text", "text": "assistant text"}]}})
        .to_string(),
    );
    lines.push(
        json!({"type": "user", "cwd": repo_s, "sessionId": "aaaaaaaa-1", "timestamp": "2026-03-04T10:00:00Z",
               "message": {"role": "user", "content": [{"type": "tool_result", "content": "tool output"}]}})
        .to_string(),
    );
    lines.push(claude_user(
        &repo_s,
        "aaaaaaaa-1",
        "<command-name>/x</command-name>",
    ));
    lines.push(r#"this is not json "user""#.to_string());
    write_claude_log(sb, "-shop/a.jsonl", &lines);
}

#[test]
fn project_sessions_hold_only_owner_messages_from_its_repo_and_worktrees() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    claude_fixture(&sb, &r);
    let mut c = client(&sb);
    let v = list(&mut c, "shop", &r);
    let s = source(&v, "sessions:shop");
    assert_eq!(s["items"], 2, "{v}");
    assert!(
        s["label"]
            .as_str()
            .unwrap()
            .ends_with("(skipped 1 unreadable lines)"),
        "{s}"
    );
    let text = chunk_text(&mut c, &r, "sessions:shop");
    assert!(
        text.contains("use tabs") && text.contains("keep it small"),
        "{text}"
    );
    for no in [
        "other repo note",
        "meta text",
        "subagent prompt",
        "assistant text",
        "tool output",
        "command-name",
    ] {
        assert!(!text.contains(no), "{no} in {text}");
    }
}

#[test]
fn me_scope_sessions_cover_every_repo() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    claude_fixture(&sb, &r);
    let v = client(&sb).ok("onboard", json!({"scope": "me"}));
    assert_eq!(v["sources"][0]["id"], "sessions:all", "{v}");
    assert_eq!(v["sources"][0]["items"], 3, "{v}");
}

#[test]
fn codex_owner_messages_are_read() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    write_codex_log(
        &sb,
        "2026/03/05/rollout-1.jsonl",
        "12345678-aaaa",
        &path(&r),
        &[
            ("user", "prefer small diffs"),
            ("user", "<environment_context>x</environment_context>"),
            ("assistant", "assistant reply"),
        ],
    );
    let mut c = client(&sb);
    let v = list(&mut c, "shop", &r);
    assert_eq!(source(&v, "sessions:shop")["items"], 1, "{v}");
    let text = chunk_text(&mut c, &r, "sessions:shop");
    assert!(text.contains("prefer small diffs"), "{text}");
    assert!(text.contains("codex session 12345678"), "{text}");
}

#[test]
fn a_key_typed_in_a_session_is_redacted() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    let key = format!("{}{}", "sk-ant-", "a".repeat(20));
    write_claude_log(
        &sb,
        "-shop/a.jsonl",
        &[claude_user(
            &path(&r),
            "aaaaaaaa-1",
            &format!("my key {key}"),
        )],
    );
    let text = chunk_text(&mut client(&sb), &r, "sessions:shop");
    assert!(text.contains("my key [redacted]"), "{text}");
    assert!(!text.contains(&key));
}

#[test]
fn a_compaction_summary_is_not_an_owner_message() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    let mut v: Value =
        serde_json::from_str(&claude_user(&path(&r), "aaaaaaaa-1", "compacted digest")).unwrap();
    v["isCompactSummary"] = json!(true);
    write_claude_log(
        &sb,
        "-shop/a.jsonl",
        &[v.to_string(), claude_user(&path(&r), "aaaaaaaa-1", "real")],
    );
    let text = chunk_text(&mut client(&sb), &r, "sessions:shop");
    assert!(
        text.contains("real") && !text.contains("compacted digest"),
        "{text}"
    );
}

#[cfg(windows)]
#[test]
fn a_windows_style_cwd_matches_its_repo() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    let cwd = path(&r).to_uppercase().replace('\\', "/");
    write_claude_log(
        &sb,
        "-shop/a.jsonl",
        &[claude_user(&cwd, "aaaaaaaa-1", "win note")],
    );
    let v = list(&mut client(&sb), "shop", &r);
    assert_eq!(source(&v, "sessions:shop")["items"], 1, "{v}");
}

#[test]
fn github_is_skipped_when_gh_is_not_logged_in() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    let v = list(&mut client(&sb), "shop", &r);
    let s = source(&v, "github:shop");
    assert_eq!(s["label"], "GitHub: skipped (gh not logged in)");
    assert_eq!(s["items"], 0);
}

#[cfg(unix)]
#[test]
fn github_items_come_from_gh() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    let prs = r#"[{"number":7,"title":"Add tea","body":"b1","createdAt":"2026-01-02T00:00:00Z"},{"number":8,"title":"Fix cart","body":"b2","createdAt":"2026-01-03T00:00:00Z"}]"#;
    let issues =
        r#"[{"number":3,"title":"Slow page","body":"b3","createdAt":"2026-01-04T00:00:00Z"}]"#;
    write_gh_stub(
        &sb.root.join("bin"),
        &format!("case \"$1\" in auth) exit 0;; pr) echo '{prs}';; issue) echo '{issues}';; esac"),
    );
    let mut c = client(&sb);
    let v = list(&mut c, "shop", &r);
    let s = source(&v, "github:shop");
    assert_eq!(s["items"], 3, "{v}");
    assert_eq!(s["label"], "GitHub PRs and issues (2 PRs, 1 issues)");
    let text = chunk_text(&mut c, &r, "github:shop");
    assert!(
        text.contains("[PR #7") && text.contains("Add tea"),
        "{text}"
    );
    assert!(text.contains("[issue #3 2026-01-04]"), "{text}");
}

#[cfg(unix)]
#[test]
fn github_is_skipped_when_gh_fails() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    write_gh_stub(
        &sb.root.join("bin"),
        "case \"$1\" in auth) exit 0;; *) echo 'boom: no remote' >&2; exit 1;; esac",
    );
    let v = list(&mut client(&sb), "shop", &r);
    assert_eq!(
        source(&v, "github:shop")["label"],
        "GitHub: skipped (gh failed: boom: no remote)"
    );
}

#[cfg(unix)]
#[test]
fn github_is_skipped_when_gh_is_missing() {
    use std::os::unix::fs::PermissionsExt;
    let sb = Sandbox::new();
    let r = repo(&sb);
    let bin = sb.root.join("bin");
    fs::remove_file(bin.join("gh")).unwrap();
    let real_git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .unwrap();
    let shim = bin.join("git");
    fs::write(
        &shim,
        format!("#!/bin/sh\nexec {} \"$@\"\n", real_git.display()),
    )
    .unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let mut c = Mcp::spawn(
        &sb,
        &sb.fixture_brain("basic"),
        &[("PATH", bin.to_str().unwrap())],
    );
    c.initialize("test-client");
    let v = list(&mut c, "shop", &r);
    assert_eq!(
        source(&v, "github:shop")["label"],
        "GitHub: skipped (gh not installed)"
    );
}

#[test]
fn a_git_worktree_elsewhere_and_a_removed_sibling_worktree_belong_to_the_repo() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    common::write(&r, "a.txt", "a");
    common::commit_all(&r, "first");
    let wt = sb.root.join("elsewhere-wt");
    git(&r, &["worktree", "add", "-q", wt.to_str().unwrap()]);
    let gone = sb.root.join("shop-wt-gone/src");
    write_claude_log(
        &sb,
        "-shop/a.jsonl",
        &[
            claude_user(&path(&wt), "aaaaaaaa-1", "from the worktree"),
            claude_user(&path(&gone), "aaaaaaaa-2", "from a removed worktree"),
            claude_user(&path(&sb.root.join("other")), "aaaaaaaa-3", "unrelated"),
        ],
    );
    let mut c = client(&sb);
    let text = chunk_text(&mut c, &r, "sessions:shop");
    assert!(text.contains("from the worktree"), "{text}");
    assert!(text.contains("from a removed worktree"), "{text}");
    assert!(!text.contains("unrelated"), "{text}");
}

#[test]
fn an_unrelated_sibling_repo_is_not_counted_but_a_real_worktree_sibling_is() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    common::write(&r, "a.txt", "a");
    common::commit_all(&r, "first");
    let wt = sb.root.join("shop-wt");
    git(&r, &["worktree", "add", "-q", wt.to_str().unwrap()]);
    let site = sb.root.join("shopping-site");
    fs::create_dir_all(&site).unwrap();
    git(&site, &["init", "-q"]);
    write_claude_log(
        &sb,
        "-shop/a.jsonl",
        &[
            claude_user(&path(&wt), "aaaaaaaa-1", "from shop-wt"),
            claude_user(&path(&site), "aaaaaaaa-2", "other site note"),
        ],
    );
    let text = chunk_text(&mut client(&sb), &r, "sessions:shop");
    assert!(text.contains("from shop-wt"), "{text}");
    assert!(!text.contains("other site note"), "{text}");
}

#[cfg(unix)]
fn running_as_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

#[cfg(unix)]
fn deny(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(0o000)).unwrap();
}

#[cfg(unix)]
#[test]
fn an_unreadable_session_file_is_named_in_the_label() {
    if running_as_root() {
        return;
    }
    let sb = Sandbox::new();
    let r = repo(&sb);
    write_claude_log(
        &sb,
        "-shop/a.jsonl",
        &[claude_user(&path(&r), "aaaaaaaa-1", "x")],
    );
    deny(&sb.root.join("claude/projects/-shop/a.jsonl"));
    let v = list(&mut client(&sb), "shop", &r);
    assert!(
        source(&v, "sessions:shop")["label"]
            .as_str()
            .unwrap()
            .ends_with("(skipped 1 unreadable files or folders)"),
        "{v}"
    );
}

#[cfg(unix)]
#[test]
fn an_unreadable_session_folder_is_named_in_the_label() {
    if running_as_root() {
        return;
    }
    let sb = Sandbox::new();
    let r = repo(&sb);
    write_claude_log(
        &sb,
        "-shop/a.jsonl",
        &[claude_user(&path(&r), "aaaaaaaa-1", "x")],
    );
    deny(&sb.root.join("claude/projects/-shop"));
    let v = list(&mut client(&sb), "shop", &r);
    let label = source(&v, "sessions:shop")["label"]
        .as_str()
        .unwrap()
        .to_string();
    // Let the sandbox clean up.
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(
        sb.root.join("claude/projects/-shop"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    assert!(
        label.ends_with("(skipped 1 unreadable files or folders)"),
        "{label}"
    );
}

#[cfg(unix)]
#[test]
fn a_full_gh_page_is_labelled_as_capped() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    let prs: Vec<Value> = (1..=1000)
        .map(
            |n| json!({"number": n, "title": "t", "body": "", "createdAt": "2026-01-02T00:00:00Z"}),
        )
        .collect();
    fs::write(sb.root.join("prs.json"), Value::Array(prs).to_string()).unwrap();
    write_gh_stub(
        &sb.root.join("bin"),
        &format!(
            "case \"$1\" in auth) exit 0;; pr) cat '{}';; issue) echo '[]';; esac",
            sb.root.join("prs.json").display()
        ),
    );
    let v = list(&mut client(&sb), "shop", &r);
    assert_eq!(
        source(&v, "github:shop")["label"],
        "GitHub PRs and issues (1000 PRs, 0 issues) (capped at 1000)"
    );
}

#[test]
fn a_repo_that_is_not_a_git_repo_says_the_worktree_list_is_unavailable() {
    let sb = Sandbox::new();
    let plain = sb.root.join("shop");
    fs::create_dir_all(&plain).unwrap();
    let v = list(&mut client(&sb), "shop", &plain);
    assert!(
        source(&v, "sessions:shop")["label"]
            .as_str()
            .unwrap()
            .ends_with("(worktree list unavailable)"),
        "{v}"
    );
}

#[test]
fn a_codex_agents_md_injection_is_not_an_owner_message() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    write_codex_log(
        &sb,
        "2026/03/05/rollout-1.jsonl",
        "12345678-aaaa",
        &path(&r),
        &[
            ("user", "# AGENTS.md instructions for /x\n\nbe brief"),
            ("user", "prefer small diffs"),
        ],
    );
    let mut c = client(&sb);
    let v = list(&mut c, "shop", &r);
    assert_eq!(source(&v, "sessions:shop")["items"], 1, "{v}");
    let text = chunk_text(&mut c, &r, "sessions:shop");
    assert!(
        text.contains("prefer small diffs") && !text.contains("be brief"),
        "{text}"
    );
}

#[test]
fn a_line_that_names_neither_user_nor_session_meta_is_not_parsed() {
    let sb = Sandbox::new();
    let r = repo(&sb);
    write_claude_log(
        &sb,
        "-shop/a.jsonl",
        &[
            common::claude_user(&path(&r), "aaaaaaaa-1", "use tabs"),
            "{broken assistant line".to_string(),
        ],
    );
    let v = list(&mut client(&sb), "shop", &r);
    let label = source(&v, "sessions:shop")["label"].as_str().unwrap();
    assert!(!label.contains("unreadable"), "{label}");
}
