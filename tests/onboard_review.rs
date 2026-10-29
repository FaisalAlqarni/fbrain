//! `onboard{scope:"review"}` over MCP stdio: the review items and only the history newer than
//! the notes.
mod common;

use common::{git, write, Mcp, Sandbox};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EXPIRED: &str = "---\nvalid_to: 2020-01-01\n---\n# Status\n\nOld status.\n";
const PRIVATE_EXPIRED: &str =
    "---\nvalid_to: 2020-01-01\nprivate: true\n---\n# Pay\n\nsecret pay\n";

/// Commits everything in `dir` with the author and committer date `date`.
fn commit_at(dir: &Path, date: &str, msg: &str) {
    git(dir, &["add", "-A"]);
    let out = Command::new("git")
        .current_dir(dir)
        .args(["commit", "-q", "-m", msg])
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .env("GIT_AUTHOR_DATE", format!("{date}T12:00:00Z"))
        .env("GIT_COMMITTER_DATE", format!("{date}T12:00:00Z"))
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "commit.gpgsign")
        .env("GIT_CONFIG_VALUE_0", "false")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A brain whose shop notes were committed on 2026-09-01 and that maps a shop repo with
/// commits on 2026-08-01 and 2026-10-01.
fn fixture(sb: &Sandbox, extra_private: bool) -> (PathBuf, PathBuf) {
    let r = sb.root.join("shop");
    fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q"]);
    write(&r, "a.txt", "a");
    commit_at(&r, "2026-08-01", "old work");
    write(&r, "b.txt", "b");
    commit_at(&r, "2026-10-01", "new work");
    let b = sb.fixture_brain("basic");
    let canon = r.canonicalize().unwrap();
    fs::write(
        b.join(".fbrain.toml"),
        format!(
            "name = \"basic\"\n\n[projects.shop]\nrepos = ['{}']\n",
            canon.display()
        ),
    )
    .unwrap();
    write(&b, "projects/shop/status.md", EXPIRED);
    if extra_private {
        write(&b, "projects/shop/pay.md", PRIVATE_EXPIRED);
    }
    git(&b, &["init", "-q"]);
    commit_at(&b, "2026-09-01", "notes");
    (b, r)
}

fn client(sb: &Sandbox, b: &Path) -> Mcp {
    let mut c = Mcp::spawn(sb, b, &[("FBRAIN_TEST_CHUNK_TOKENS", "100000")]);
    c.initialize("test-client");
    c
}

fn has_item(v: &Value, rel: &str) -> bool {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["rel_path"] == rel)
}

#[test]
fn review_lists_items_and_only_newer_history() {
    let sb = Sandbox::new();
    let (b, _) = fixture(&sb, false);
    let v = client(&sb, &b).ok("onboard", json!({"scope": "review"}));
    assert!(has_item(&v, "projects/shop/status.md"), "{v}");
    let git_src = v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "git:shop")
        .unwrap_or_else(|| panic!("no git:shop in {v}"));
    assert_eq!(git_src["items"], 1);
}

#[test]
fn review_done_reply_holds_the_item_notes() {
    let sb = Sandbox::new();
    let (b, _) = fixture(&sb, false);
    let v = client(&sb, &b).ok("onboard", json!({"scope": "review", "consent": []}));
    assert!(
        v["notes"]["projects/shop/status.md"]
            .as_str()
            .unwrap()
            .contains("Old status."),
        "{v}"
    );
    assert!(has_item(&v, "projects/shop/status.md"), "{v}");
}

#[test]
fn review_has_no_docs_source() {
    let sb = Sandbox::new();
    let (b, _) = fixture(&sb, false);
    let v = client(&sb, &b).ok("onboard", json!({"scope": "review"}));
    for s in v["sources"].as_array().unwrap() {
        assert!(!s["id"].as_str().unwrap().starts_with("docs:"), "{v}");
    }
}

#[test]
fn a_private_review_item_is_dropped() {
    let sb = Sandbox::new();
    let (b, _) = fixture(&sb, true);
    let mut c = client(&sb, &b);
    let listed = c.ok("onboard", json!({"scope": "review"}));
    assert!(has_item(&listed, "projects/shop/status.md"), "{listed}");
    assert!(!has_item(&listed, "projects/shop/pay.md"), "{listed}");
    let done = c.ok("onboard", json!({"scope": "review", "consent": []}));
    assert!(!has_item(&done, "projects/shop/pay.md"), "{done}");
    assert!(
        done["notes"].get("projects/shop/pay.md").is_none(),
        "{done}"
    );
    assert!(!done.to_string().contains("secret pay"), "{done}");
}

#[test]
fn a_mapped_project_without_a_review_item_is_not_collected() {
    let sb = Sandbox::new();
    let (b, _) = fixture(&sb, false);
    let tea = sb.root.join("tea");
    fs::create_dir_all(&tea).unwrap();
    git(&tea, &["init", "-q"]);
    write(&tea, "t.txt", "t");
    commit_at(&tea, "2026-10-02", "tea work");
    let cfg = b.join(".fbrain.toml");
    let mut t = fs::read_to_string(&cfg).unwrap();
    t.push_str(&format!(
        "\n[projects.tea]\nrepos = ['{}']\n",
        tea.canonicalize().unwrap().display()
    ));
    fs::write(&cfg, t).unwrap();
    commit_at(&b, "2026-09-01", "map tea");
    let v = client(&sb, &b).ok("onboard", json!({"scope": "review"}));
    let ids: Vec<_> = v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"git:shop"), "{ids:?}");
    assert!(!ids.iter().any(|i| i.ends_with(":tea")), "{ids:?}");
}
