//! The reply after the last chunk (existing notes, paths, instructions), `map_repo` on an
//! onboarded BRIEF, and the `onboard` and `review` MCP prompts.
mod common;

use common::{commit_all, git, write, Mcp, Sandbox};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const BRIEF: &str = "# Shop\n\n## What it is\n\nTea.\n";

/// A git brain; `with_brief` adds the shop BRIEF and one decision.
fn brain(sb: &Sandbox, with_brief: bool) -> PathBuf {
    let b = sb.fixture_brain("basic");
    if with_brief {
        write(&b, "projects/shop/BRIEF.md", BRIEF);
        write(
            &b,
            "projects/shop/decisions/Decision - Cash only.md",
            "# Cash only\n\nWe take cash.\n",
        );
    }
    git(&b, &["init", "-q"]);
    commit_all(&b, "init");
    b
}

fn repo(sb: &Sandbox) -> PathBuf {
    let r = sb.root.join("shop");
    fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q"]);
    r
}

fn client(sb: &Sandbox, b: &Path, env: &[(&str, &str)]) -> Mcp {
    let mut c = Mcp::spawn(sb, b, env);
    c.initialize("test-client");
    c
}

fn done(c: &mut Mcp, r: &Path) -> Value {
    c.ok(
        "onboard",
        json!({"scope": "shop", "repo": r, "consent": []}),
    )
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect()
}

#[test]
fn the_done_reply_holds_the_existing_brief_and_instructions() {
    let sb = Sandbox::new();
    let b = brain(&sb, true);
    let r = repo(&sb);
    let v = done(&mut client(&sb, &b, &[]), &r);
    assert!(v["notes"]["projects/shop/BRIEF.md"]
        .as_str()
        .unwrap()
        .contains("Tea."));
    assert!(strings(&v["paths"]).contains(&"projects/shop/decisions/Decision - Cash only.md"));
    assert_eq!(v["repo"], r.display().to_string());
    let text = v["instructions"].as_str().unwrap();
    assert!(!text.is_empty());
    let again = done(&mut client(&sb, &b, &[]), &r);
    assert_eq!(again["instructions"], text);
    assert_eq!(v["page"], 1);
    assert_eq!(v["pages"], 1);
}

#[test]
fn a_private_note_never_appears() {
    let sb = Sandbox::new();
    let b = brain(&sb, true);
    write(
        &b,
        "projects/shop/decisions/Decision - Salary.md",
        "---\nprivate: true\n---\n# Salary\n\nsecret pay\n",
    );
    write(
        &b,
        "projects/shop/BRIEF.md",
        "---\nprivate: true\n---\n# Shop\n\nsecret brief\n",
    );
    let r = repo(&sb);
    let v = done(&mut client(&sb, &b, &[]), &r);
    let all = v.to_string();
    assert!(!all.contains("Salary"), "{all}");
    assert!(!all.contains("secret"), "{all}");
    assert!(strings(&v["paths"]).contains(&"projects/shop/decisions/Decision - Cash only.md"));
}

#[test]
fn a_large_done_reply_is_paged() {
    let sb = Sandbox::new();
    let b = brain(&sb, false);
    let r = repo(&sb);
    for i in 1..=30 {
        write(&r, &format!("f{i}.txt"), "x");
        commit_all(&r, &format!("c{i}\n\n{}", "g".repeat(200)));
    }
    let mut c = client(&sb, &b, &[("FBRAIN_TEST_CHUNK_TOKENS", "100")]);
    let mut v = c.ok(
        "onboard",
        json!({"scope": "shop", "repo": r, "consent": ["git:shop"]}),
    );
    while v["done"] != true {
        v = c.ok(
            "onboard_summary",
            json!({"cursor": v["cursor"], "summary": "s".repeat(4000)}),
        );
    }
    assert_eq!(v["pages"], 2, "{}", v["pages"]);
    // The instructions take some of page 1's room: 19 of 4000 characters fit, not 20.
    assert_eq!(v["summaries"].as_array().unwrap().len(), 19);
    let p2 = c.ok("onboard_page", json!({"page": 2}));
    assert_eq!(p2["page"], 2);
    assert_eq!(p2["pages"], 2);
    assert_eq!(p2["summaries"].as_array().unwrap().len(), 11);
    let e = c.call("onboard_page", json!({"page": 3}));
    assert_eq!(e["isError"], true);
    assert_eq!(e["content"][0]["text"], "no page 3; pages are 1 to 2");
}

fn propose_brief(c: &mut Mcp) -> Value {
    c.ok(
        "propose",
        json!({"op": "add", "target": "projects/shop/BRIEF.md", "body": BRIEF,
               "rationale": "drafted from onboarding", "source": "onboard"}),
    )
}

fn proposal_text(b: &Path, id: &str) -> String {
    fs::read_to_string(b.join(format!("inbox/{id}.md")))
        .unwrap_or_else(|_| panic!("no proposal {id} in inbox"))
}

#[test]
fn a_brief_proposed_in_a_project_session_maps_the_repo() {
    let sb = Sandbox::new();
    let b = brain(&sb, false);
    let r = repo(&sb);
    let mut c = client(&sb, &b, &[]);
    done(&mut c, &r);
    let p = propose_brief(&mut c);
    let id = p["id"].as_str().unwrap();
    assert!(proposal_text(&b, id).contains("map_repo:"));
    commit_all(&b, "proposals");
    sb.cmd()
        .arg("--brain")
        .arg(&b)
        .args(["review", id, "--approve", "--yes-i-am-faisal"])
        .assert()
        .success();
    let cfg: toml::Table = fs::read_to_string(b.join(".fbrain.toml"))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        cfg["projects"]["shop"]["repos"][0].as_str().unwrap(),
        fs::canonicalize(&r).unwrap().to_str().unwrap()
    );
}

#[test]
fn a_brief_proposed_with_no_session_has_no_map_repo() {
    let sb = Sandbox::new();
    let b = brain(&sb, false);
    let p = propose_brief(&mut client(&sb, &b, &[]));
    let text = proposal_text(&b, p["id"].as_str().unwrap());
    assert!(!text.contains("map_repo"), "{text}");
}

#[test]
fn prompts_are_listed() {
    let sb = Sandbox::new();
    let b = brain(&sb, false);
    let mut c = Mcp::spawn(&sb, &b, &[]);
    let init = c.initialize("test-client");
    assert!(
        init["result"]["capabilities"]["prompts"].is_object(),
        "{init}"
    );
    let list = c.request("prompts/list", json!({}));
    let names: Vec<_> = list["result"]["prompts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["onboard", "review"]);
}

#[test]
fn the_onboard_prompt_names_the_scope() {
    let sb = Sandbox::new();
    let b = brain(&sb, false);
    let mut c = client(&sb, &b, &[]);
    let r = c.request(
        "prompts/get",
        json!({"name": "onboard", "arguments": {"scope": "shop"}}),
    );
    let msgs = r["result"]["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 1, "{r}");
    let text = msgs[0]["content"]["text"].as_str().unwrap();
    assert!(text.contains("onboard") && text.contains("shop"), "{text}");
}

#[test]
fn a_repo_mapped_to_another_project_is_refused() {
    let sb = Sandbox::new();
    let b = brain(&sb, false);
    let r = repo(&sb);
    let canon = fs::canonicalize(&r).unwrap();
    let toml = b.join(".fbrain.toml");
    let mut cfg = fs::read_to_string(&toml).unwrap();
    cfg.push_str(&format!(
        "\n[projects.other]\nrepos = [{:?}]\n",
        canon.to_str().unwrap()
    ));
    fs::write(&toml, cfg).unwrap();
    let e = client(&sb, &b, &[]).call(
        "onboard",
        json!({"scope": "shop", "repo": r, "consent": []}),
    );
    assert_eq!(e["isError"], true, "{e}");
    assert_eq!(
        e["content"][0]["text"],
        format!(
            "repo {} is already mapped to project other",
            canon.display()
        )
    );
}

#[test]
fn map_repo_holds_the_canonical_repo_path() {
    let sb = Sandbox::new();
    let b = brain(&sb, false);
    let r = repo(&sb);
    let odd = format!("{}/./", r.display());
    let mut c = client(&sb, &b, &[]);
    let v = c.ok(
        "onboard",
        json!({"scope": "shop", "repo": odd, "consent": []}),
    );
    let canon = fs::canonicalize(&r).unwrap();
    assert_eq!(v["repo"], canon.display().to_string());
    let p = propose_brief(&mut c);
    let text = proposal_text(&b, p["id"].as_str().unwrap());
    assert!(
        text.contains(&format!("map_repo: {}", canon.display())),
        "{text}"
    );
}

#[test]
fn an_unreadable_note_is_left_out_like_a_hidden_one() {
    let sb = Sandbox::new();
    let b = brain(&sb, true);
    fs::write(
        b.join("projects/shop/decisions/Decision - Broken.md"),
        [0xff, 0xfe, 0xfd],
    )
    .unwrap();
    let r = repo(&sb);
    let v = done(&mut client(&sb, &b, &[]), &r);
    let all = v.to_string();
    assert!(!all.contains("Broken"), "{all}");
    assert!(strings(&v["paths"]).contains(&"projects/shop/decisions/Decision - Cash only.md"));
}

#[test]
fn notes_and_instructions_count_against_the_first_page() {
    let sb = Sandbox::new();
    let b = brain(&sb, true);
    write(
        &b,
        "projects/shop/BRIEF.md",
        &format!("# Shop\n\n{}\n", "w".repeat(30_000)),
    );
    git(&b, &["add", "-A"]);
    commit_all(&b, "long brief");
    let r = repo(&sb);
    for i in 1..=30 {
        write(&r, &format!("f{i}.txt"), "x");
        commit_all(&r, &format!("c{i}\n\n{}", "g".repeat(200)));
    }
    let mut c = client(&sb, &b, &[("FBRAIN_TEST_CHUNK_TOKENS", "100")]);
    let mut v = c.ok(
        "onboard",
        json!({"scope": "shop", "repo": r, "consent": ["git:shop"]}),
    );
    while v["done"] != true {
        v = c.ok(
            "onboard_summary",
            json!({"cursor": v["cursor"], "summary": "s".repeat(4000)}),
        );
    }
    let first = v["summaries"].as_array().unwrap().len();
    let p2 = c.ok("onboard_page", json!({"page": 2}));
    let second = p2["summaries"].as_array().unwrap().len();
    assert_eq!(first + second, 30);
    // 80 000 minus the 30 000 character brief and the instructions leaves room for 11 or fewer.
    assert!(first <= 11, "{first}");
    assert_eq!(v["pages"], 2);
}

/// A brain as `init` leaves it: `ME.md` is the stub.
fn fresh_brain(sb: &Sandbox) -> PathBuf {
    let b = sb.root.join("fresh");
    sb.cmd()
        .args(["init", "--no-model"])
        .arg(&b)
        .assert()
        .success();
    b
}

fn add_me(c: &mut Mcp) -> Value {
    c.call(
        "propose",
        json!({"op": "add", "target": "ME.md", "body": "# Me\n\n## Role\n\nBaker.\n",
               "source": "owner interview", "rationale": "profile"}),
    )
}

#[cfg(unix)]
#[test]
fn add_fills_the_me_stub_that_init_wrote() {
    let sb = Sandbox::new();
    let b = fresh_brain(&sb);
    let r = add_me(&mut client(&sb, &b, &[]));
    assert_ne!(r["isError"], true, "{r}");
    let reply: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
    let mut cmd = sb.std_cmd();
    cmd.arg("--brain")
        .arg(&b)
        .args(["review", reply["id"].as_str().unwrap(), "--approve"]);
    let out = common::owner_output(cmd);
    assert!(out.status.success(), "{out:?}");
    let me = fs::read_to_string(b.join("ME.md")).unwrap();
    assert!(me.contains("Baker."), "{me}");
    assert!(!me.contains("init-stub"), "{me}");
}

#[test]
fn add_is_refused_once_the_owner_edited_the_me_stub() {
    let sb = Sandbox::new();
    let b = fresh_brain(&sb);
    // The marker stays: only the untouched stub counts as missing.
    let mine = "# Me\n\n<!-- fbrain:init-stub -->\n\nI bake.\n";
    write(&b, "ME.md", mine);
    let r = add_me(&mut client(&sb, &b, &[]));
    assert_eq!(r["isError"], true, "{r}");
    assert_eq!(
        r["content"][0]["text"],
        "target exists: ME.md (use --op update or supersede)"
    );
    assert_eq!(fs::read_to_string(b.join("ME.md")).unwrap(), mine);
}
