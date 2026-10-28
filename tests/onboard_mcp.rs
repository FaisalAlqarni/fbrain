//! `onboard` over MCP stdio: the source list for a project, before any consent.
mod common;

use common::{commit_all, git, write, Mcp, Sandbox};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn client(sb: &Sandbox) -> Mcp {
    let mut c = Mcp::spawn(sb, &sb.fixture_brain("basic"), &[]);
    c.initialize("test-client");
    c
}

fn empty_repo(sb: &Sandbox) -> PathBuf {
    let r = sb.root.join("shop");
    fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q"]);
    r
}

fn list(c: &mut Mcp, repo: &PathBuf) -> Value {
    c.ok("onboard", json!({"scope": "shop", "repo": repo}))
}

fn source<'a>(v: &'a Value, id: &str) -> &'a Value {
    v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("no source {id} in {v}"))
}

#[test]
fn onboard_is_listed_in_tools() {
    let sb = Sandbox::new();
    let mut c = client(&sb);
    let list = c.request("tools/list", json!({}));
    let names: Vec<_> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"onboard"), "{names:?}");
}

#[test]
fn a_project_lists_docs_then_git_with_counts() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    write(&r, "README.md", "Shop sells tea.");
    commit_all(&r, "one");
    write(&r, "a.txt", "a");
    commit_all(&r, "two");
    write(&r, "b.txt", "b");
    commit_all(&r, "three");
    let v = list(&mut client(&sb), &r);
    let ids: Vec<_> = v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["docs:shop", "git:shop", "sessions:shop", "github:shop"]
    );
    assert_eq!(source(&v, "git:shop")["items"], 3);
    assert_eq!(source(&v, "docs:shop")["items"], 1);
    assert_eq!(source(&v, "docs:shop")["kind"], "docs");
    assert_eq!(source(&v, "docs:shop")["bytes"], "Shop sells tea.".len());
    assert!(v["next"].as_str().unwrap().contains("consent"), "{v}");
}

#[test]
fn a_repo_without_commits_lists_git_with_zero_items() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    let v = list(&mut client(&sb), &r);
    assert_eq!(source(&v, "git:shop")["items"], 0);
    assert_eq!(source(&v, "git:shop")["bytes"], 0);
}

#[test]
fn an_unmapped_project_without_repo_is_an_error() {
    let sb = Sandbox::new();
    let r = client(&sb).call("onboard", json!({"scope": "ghost"}));
    assert_eq!(r["isError"], true, "{r}");
    assert_eq!(
        r["content"][0]["text"],
        "project ghost has no mapped repo; pass repo with the repo path"
    );
}

#[test]
fn each_commit_lists_only_its_own_files() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    write(&r, "a.txt", "a");
    commit_all(&r, "first");
    write(&r, "b.txt", "b");
    commit_all(&r, "second");
    let v = list(&mut client(&sb), &r);
    let want = "first\n\n\n\nfiles: a.txt".len() + "second\n\n\n\nfiles: b.txt".len();
    assert_eq!(source(&v, "git:shop")["bytes"], want);
}

#[cfg(unix)]
#[test]
fn a_symlinked_context_file_is_not_read() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    write(&r, "README.md", "Shop sells tea.");
    let outside = sb.root.join("outside.txt");
    fs::write(&outside, "outside secret").unwrap();
    std::os::unix::fs::symlink(&outside, r.join("AGENTS.md")).unwrap();
    let v = list(&mut client(&sb), &r);
    assert_eq!(source(&v, "docs:shop")["items"], 1);
}

#[test]
fn a_secret_in_a_commit_message_counts_as_redacted() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    write(&r, "a.txt", "a");
    commit_all(&r, "token=abcd1234");
    let v = list(&mut client(&sb), &r);
    let want = "token=[redacted]\n\n\n\nfiles: a.txt".len();
    assert_eq!(source(&v, "git:shop")["bytes"], want);
}

fn commits(r: &Path, n: usize, body_len: usize) {
    for i in 1..=n {
        let body = ((b'a' + (i - 1) as u8) as char)
            .to_string()
            .repeat(body_len);
        write(r, &format!("f{i}.txt"), "x");
        commit_all(r, &format!("c{i}\n\n{body}"));
    }
}

fn consent(c: &mut Mcp, r: &Path) -> Value {
    c.ok(
        "onboard",
        json!({"scope": "shop", "repo": r, "consent": ["git:shop"]}),
    )
}

fn answer(c: &mut Mcp, cursor: &Value, summary: &str) -> Value {
    c.ok(
        "onboard_summary",
        json!({"cursor": cursor, "summary": summary}),
    )
}

fn summaries(v: &Value) -> Vec<&str> {
    v["summaries"]
        .as_array()
        .unwrap_or_else(|| panic!("not done: {v}"))
        .iter()
        .map(|s| s["summary"].as_str().unwrap())
        .collect()
}

fn with_chunk_tokens(sb: &Sandbox, n: &str) -> Mcp {
    let mut c = Mcp::spawn(
        sb,
        &sb.fixture_brain("basic"),
        &[("FBRAIN_TEST_CHUNK_TOKENS", n)],
    );
    c.initialize("test-client");
    c
}

#[test]
fn consent_pages_every_chunk_then_returns_all_summaries() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    commits(&r, 3, 200);
    let mut c = with_chunk_tokens(&sb, "100");
    let v = consent(&mut c, &r);
    assert_eq!(v["chunk"]["of"], 3, "{v}");
    assert!(!v["instructions"].as_str().unwrap().is_empty());
    assert!(!v["rules"].as_str().unwrap().is_empty());
    assert!(v["chunk"]["text"].as_str().unwrap().contains("c1"));
    let v = answer(&mut c, &v["cursor"], "s1");
    assert!(v.get("instructions").is_none(), "{v}");
    assert_eq!(v["chunk"]["n"], 2);
    assert_eq!(v["remaining"], 1);
    assert!(!v["rules"].as_str().unwrap().is_empty());
    let v = answer(&mut c, &v["cursor"], "s2");
    let v = answer(&mut c, &v["cursor"], "s3");
    assert_eq!(v["done"], true, "{v}");
    assert_eq!(summaries(&v), ["s1", "s2", "s3"]);
}

#[test]
fn a_second_run_uses_the_cache() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    commits(&r, 3, 200);
    {
        let mut c = with_chunk_tokens(&sb, "100");
        let mut v = consent(&mut c, &r);
        for s in ["s1", "s2", "s3"] {
            v = answer(&mut c, &v["cursor"], s);
        }
    }
    let v = consent(&mut with_chunk_tokens(&sb, "100"), &r);
    assert_eq!(summaries(&v), ["s1", "s2", "s3"]);
}

#[test]
fn a_new_commit_pages_only_the_last_chunk() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    commits(&r, 6, 100);
    {
        let mut c = with_chunk_tokens(&sb, "80");
        let mut v = consent(&mut c, &r);
        assert_eq!(v["chunk"]["of"], 3, "{v}");
        for s in ["s1", "s2", "s3"] {
            v = answer(&mut c, &v["cursor"], s);
        }
        assert_eq!(v["done"], true);
    }
    write(&r, "f7.txt", "x");
    commit_all(&r, &format!("c7\n\n{}", "g".repeat(100)));
    let mut c = with_chunk_tokens(&sb, "80");
    let v = consent(&mut c, &r);
    assert_eq!(v["chunk"]["n"], 4, "{v}");
    assert_eq!(v["remaining"], 0);
    let v = answer(&mut c, &v["cursor"], "s4");
    assert_eq!(summaries(&v), ["s1", "s2", "s3", "s4"]);
}

#[test]
fn an_old_cursor_is_refused() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    commits(&r, 3, 200);
    let mut c = with_chunk_tokens(&sb, "100");
    let v = consent(&mut c, &r);
    let a = v["cursor"].clone();
    answer(&mut c, &a, "s1");
    let e = c.call("onboard_summary", json!({"cursor": a, "summary": "again"}));
    assert_eq!(e["isError"], true);
    assert_eq!(
        e["content"][0]["text"],
        "unknown cursor; call onboard again"
    );
}

#[test]
fn a_cursor_without_a_session_is_refused() {
    let sb = Sandbox::new();
    let e = client(&sb).call("onboard_summary", json!({"cursor": "ab:0", "summary": "s"}));
    assert_eq!(e["isError"], true);
    assert_eq!(
        e["content"][0]["text"],
        "unknown cursor; call onboard again"
    );
}

#[test]
fn an_unknown_consent_id_is_refused() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    let e = client(&sb).call(
        "onboard",
        json!({"scope": "shop", "repo": r, "consent": ["git:nope"]}),
    );
    assert_eq!(e["isError"], true);
    assert_eq!(e["content"][0]["text"], "unknown source id: git:nope");
}

#[test]
fn a_long_summary_is_refused() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    commits(&r, 1, 10);
    let mut c = client(&sb);
    let v = consent(&mut c, &r);
    let e = c.call(
        "onboard_summary",
        json!({"cursor": v["cursor"], "summary": "s".repeat(16_001)}),
    );
    assert_eq!(e["isError"], true);
    assert_eq!(
        e["content"][0]["text"],
        "summary is longer than 16000 characters"
    );
}

#[test]
fn an_empty_consent_is_done_with_no_summaries() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    let v = client(&sb).ok(
        "onboard",
        json!({"scope": "shop", "repo": r, "consent": []}),
    );
    assert_eq!(v["done"], true);
    assert_eq!(v["summaries"], json!([]));
}

#[test]
fn redacted_text_reaches_the_chunk() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    write(&r, "a.txt", "a");
    commit_all(&r, "token=abcd1234");
    let v = consent(&mut client(&sb), &r);
    let text = v["chunk"]["text"].as_str().unwrap();
    assert!(text.contains("token=[redacted]"), "{text}");
    assert!(!text.contains("abcd1234"));
}

#[test]
fn an_empty_commit_keeps_its_whole_body_and_lists_no_files() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    git(
        &r,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "sub",
            "-m",
            "p1",
            "-m",
            "p2",
        ],
    );
    let v = list(&mut client(&sb), &r);
    assert_eq!(
        source(&v, "git:shop")["bytes"],
        "sub\n\np1\n\np2\n\nfiles: ".len()
    );
}

#[cfg(unix)]
#[test]
fn a_symlinked_docs_folder_is_not_read() {
    let sb = Sandbox::new();
    let r = empty_repo(&sb);
    write(&r, "README.md", "Shop sells tea.");
    let outside = sb.root.join("outside");
    write(&outside, "x.md", "outside text");
    std::os::unix::fs::symlink(&outside, r.join("docs")).unwrap();
    let v = list(&mut client(&sb), &r);
    assert_eq!(source(&v, "docs:shop")["items"], 1);
    assert_eq!(source(&v, "docs:shop")["label"], "README and 0 docs files");
}
