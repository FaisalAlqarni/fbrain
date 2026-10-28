//! `onboard` over MCP stdio: the source list for a project, before any consent.
mod common;

use common::{commit_all, git, write, Mcp, Sandbox};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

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
    assert_eq!(ids, ["docs:shop", "git:shop"]);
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
