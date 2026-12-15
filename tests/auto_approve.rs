//! Automatic approval at `fbrain propose` time, `fbrain undo` and the digest in `fbrain inbox`.
//! Most tests install the real embedding model (FBRAIN_TEST_MODEL_DIR): without scores nothing is
//! approved, so a test of another rule would pass for the wrong reason.
mod common;

use common::Sandbox;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as Std;

const GUARD: &str = "refusing non-interactive review: proposals are approved by Faisal";
const LOG: &str = "projects/shop/work-log/2026-12.md";
const RULES: &str = "enabled,safe-target,op,path,size,source,similarity,no-secrets";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Std::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "commit.gpgsign")
        .env("GIT_CONFIG_VALUE_0", "false")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// At most this many tests hold the model at once: each starts a resident process that loads it,
/// and on a busy machine the start times out, which (correctly) keeps every proposal for review
/// and fails the test for the wrong reason.
const MODEL_SLOTS: usize = 4;

struct Slot;

static BUSY: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
static FREE: std::sync::Condvar = std::sync::Condvar::new();

impl Slot {
    fn take() -> Slot {
        let mut n = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        while *n >= MODEL_SLOTS {
            n = FREE.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
        Slot
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        *BUSY.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        FREE.notify_one();
    }
}

struct Fx {
    // Declared first, so the sandbox (and its resident process) is gone before the slot is free.
    sb: Sandbox,
    b: PathBuf,
    _slot: Option<Slot>,
}

/// The `semantic` fixture as a committed git brain with the extra notes the tests use, and the
/// embedding model installed when `model` is set. `config` is appended to `.fbrain.toml`.
fn fx_with(config: &str, model: bool) -> Fx {
    let slot = model.then(Slot::take);
    let sb = Sandbox::new();
    let b = sb.fixture_brain("semantic");
    fs::write(
        b.join(".fbrain.toml"),
        format!("name = \"semantic\"\n{config}"),
    )
    .unwrap();
    let write = |rel: &str, text: &str| {
        fs::create_dir_all(b.join(rel).parent().unwrap()).unwrap();
        fs::write(b.join(rel), text).unwrap();
    };
    write(LOG, "# Work log\n\n- Monday: the build was fixed.\n");
    write(
        "projects/shop/work-log/pinned.md",
        "---\nprotected: true\n---\n# Pinned\n\n- Glaciers carve wide valleys over thousands of years.\n",
    );
    write(
        "projects/shop/aquarium.md",
        "---\nprivate: true\n---\n# Aquarium\n\nThe reef tank needs its salinity checked every Sunday morning.\n",
    );
    if model {
        sb.cmd()
            .env(
                "FBRAIN_TEST_MODEL_DIR",
                std::env::var("FBRAIN_TEST_MODEL_DIR").expect("set FBRAIN_TEST_MODEL_DIR"),
            )
            .env_remove("FBRAIN_OFFLINE")
            .args(["doctor", "--fix"])
            .assert()
            .success();
    }
    git(&b, &["init", "-q"]);
    git(&b, &["add", "-A"]);
    git(&b, &["commit", "-q", "-m", "init"]);
    Fx { sb, b, _slot: slot }
}

const ON: &str = "[auto_approve]\nenabled = true\n";

fn fx(config: &str) -> Fx {
    fx_with(config, true)
}

impl Fx {
    fn propose_cmd(&self, args: &[&str], body: &str) -> assert_cmd::Command {
        let mut c = self.sb.cmd();
        c.arg("--brain")
            .arg(&self.b)
            .arg("propose")
            .args(["--rationale", "r", "--source", "s", "--by", "codex"])
            .args(args)
            .write_stdin(body.to_string());
        c
    }

    /// Proposes with `--json` and returns the printed object.
    fn propose(&self, args: &[&str], body: &str) -> Value {
        let mut c = self.propose_cmd(args, body);
        c.arg("--json");
        serde_json::from_slice(&c.assert().success().get_output().stdout).unwrap()
    }

    fn propose_text(&self, args: &[&str], body: &str) -> String {
        String::from_utf8(
            self.propose_cmd(args, body)
                .assert()
                .success()
                .get_output()
                .stdout
                .clone(),
        )
        .unwrap()
    }

    fn undo(&self, id: &str) -> assert_cmd::assert::Assert {
        self.sb
            .cmd()
            .arg("--brain")
            .arg(&self.b)
            .args(["undo", id, "--yes-i-am-faisal"])
            .assert()
    }

    fn inbox(&self, extra: &[&str]) -> String {
        let o = self
            .sb
            .cmd()
            .arg("--brain")
            .arg(&self.b)
            .arg("inbox")
            .args(extra)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        String::from_utf8(o).unwrap()
    }

    fn exists(&self, rel: &str) -> bool {
        self.b.join(rel).exists()
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.b.join(rel)).unwrap()
    }

    fn head(&self, format: &str) -> String {
        git(&self.b, &["log", "-1", &format!("--format={format}")])
    }

    fn commit_all(&self, msg: &str) {
        git(&self.b, &["add", "-A"]);
        git(&self.b, &["commit", "-q", "-m", msg]);
    }
}

fn id_of(v: &Value) -> String {
    v["id"].as_str().unwrap().to_string()
}

fn add(target: &str) -> [&str; 4] {
    ["--op", "add", "--target", target]
}

const CATS: &str = "Two cats sleep on the warm roof tiles all afternoon.\n";
const MARATHON: &str = "The marathon route crosses the river twice near the old stone bridge.\n";
const BASIL: &str = "Basil grows best on a sunny windowsill with very little water.\n";
const ORCHESTRA: &str = "The orchestra rehearses Beethoven symphonies on Thursday evenings.\n";
const REFUNDS: &str =
    "A customer who cancels a yearly plan within a month gets all of the money returned.\n";

fn kept_reason(v: &Value) -> String {
    assert_eq!(v["auto"]["approved"], false, "{v}");
    v["auto"]["reason"].as_str().unwrap().to_string()
}

#[test]
fn an_add_in_paths_is_approved_with_trailers_and_one_commit_each_for_proposal_and_approval() {
    let f = fx(ON);
    let out = f.propose_text(&add("projects/shop/work-log/2026-12-15.md"), CATS);
    let subject = f.head("%s");
    let id = subject
        .trim()
        .strip_prefix("fbrain: add projects/shop/work-log/2026-12-15.md (")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap()
        .to_string();
    let sha7 = git(&f.b, &["rev-parse", "--short=7", "HEAD"]);
    assert_eq!(out, format!("auto-approved {id} ({})\n", sha7.trim()));
    let note = f.read("projects/shop/work-log/2026-12-15.md");
    assert!(
        note.contains("proposed_by: codex\n") && note.ends_with(CATS),
        "{note}"
    );
    assert!(!f.exists(&format!("inbox/{id}.md")));
    let msg = f.head("%B");
    assert!(
        msg.contains(&format!(
            "\n\nfbrain-auto: rules={RULES}; model=none\nfbrain-proposer: codex"
        )),
        "{msg}"
    );
    // The proposal went into history first, so undo can bring it back.
    assert_eq!(
        git(&f.b, &["log", "-2", "--format=%s"])
            .lines()
            .nth(1)
            .unwrap(),
        format!("fbrain: propose {id}")
    );
    assert_eq!(git(&f.b, &["status", "--porcelain"]), "");
}

#[test]
fn json_output_carries_the_auto_verdict_and_nothing_is_added_when_auto_is_off() {
    let f = fx(ON);
    let v = f.propose(&add("projects/shop/work-log/a.md"), MARATHON);
    assert_eq!(v["auto"]["approved"], true);
    assert_eq!(v["auto"]["model"], "none");
    assert_eq!(v["auto"]["rules"].as_array().unwrap().len(), 8);
    assert_eq!(v["auto"]["commit"].as_str().unwrap().len(), 40);

    let off = fx_with("", false);
    let v = off.propose(&add("projects/shop/work-log/a.md"), CATS);
    assert!(v.get("auto").is_none(), "{v}");
    let text = off.propose_text(&add("projects/shop/work-log/b.md"), BASIL);
    assert!(
        text.starts_with("proposed inbox/") && !text.contains("kept for review"),
        "{text}"
    );
    let disabled = fx_with("[auto_approve]\nenabled = false\n", false);
    let text = disabled.propose_text(&add("projects/shop/work-log/b.md"), BASIL);
    assert!(
        !text.contains("kept for review") && !text.contains("auto-approved"),
        "{text}"
    );
    assert!(disabled.b.join("inbox").read_dir().unwrap().count() == 1);
}

#[test]
fn an_update_that_appends_to_a_work_log_is_approved_and_an_edit_is_not() {
    let f = fx(ON);
    let up = ["--op", "update", "--target", LOG];
    let v = f.propose(
        &up,
        "# Work log\n\n- Monday: the build was fixed.\n- Tuesday: shipped the cats page.\n",
    );
    assert_eq!(v["auto"]["approved"], true, "{v}");
    assert!(v["auto"]["rules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r == "append-only"));
    assert!(f.read(LOG).contains("- Tuesday: shipped the cats page.\n"));
    assert!(f.read(LOG).contains("- Monday: the build was fixed.\n"));

    let before = f.read(LOG);
    let v = f.propose(
        &up,
        "# Work log\n\n- Monday: the build was NOT fixed.\n- Tuesday: shipped the cats page.\n",
    );
    assert_eq!(
        kept_reason(&v),
        "the update changes existing lines instead of appending"
    );
    assert!(f.exists(&format!("inbox/{}.md", id_of(&v))));
    assert_eq!(f.read(LOG), before);

    let text = f.propose_text(&up, "# Work log\n\n- nothing here\n");
    assert!(
        text.contains("kept for review: the update changes existing lines instead of appending"),
        "{text}"
    );
}

#[test]
fn an_update_outside_a_work_log_is_kept_even_when_it_appends() {
    let f = fx("[auto_approve]\nenabled = true\npaths = [\"projects/**\"]\n");
    let v = f.propose(
        &["--op", "update", "--target", "projects/shop/deploy.md"],
        "# Deploy\n\nThe release pipeline builds a container image and rolls it out to the cluster.\n\nBasil.\n",
    );
    assert_eq!(
        kept_reason(&v),
        "an update is only approved for notes in a work-log folder"
    );
}

#[test]
fn every_rule_that_fails_keeps_the_proposal_in_the_inbox_with_its_reason() {
    let f = fx("[auto_approve]\nenabled = true\nmax_bytes = 200\nmax_conflict_score = 0.0\n");
    // Rule 2: outside paths.
    let v = f.propose(&add("projects/shop/ideas.md"), CATS);
    assert_eq!(kept_reason(&v), "the target is not in paths");
    // Rule 4: too big.
    let v = f.propose(
        &add("projects/shop/work-log/big.md"),
        &"cats sleep. ".repeat(40),
    );
    assert!(kept_reason(&v).starts_with("the body is 480 bytes, over max_bytes 200"));
    // Rule 5: no source.
    let out =
        f.sb.cmd()
            .arg("--brain")
            .arg(&f.b)
            .args([
                "--json",
                "propose",
                "--rationale",
                "r",
                "--source",
                "",
                "--by",
                "codex",
            ])
            .args(add("projects/shop/work-log/nosrc.md"))
            .write_stdin(BASIL)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
    let v: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(kept_reason(&v), "the proposal has no source");
    // Rule 6: a similar note scores over the limit (0.0 here).
    let v = f.propose(&add("projects/shop/work-log/refunds.md"), REFUNDS);
    assert!(
        kept_reason(&v).contains("over max_conflict_score 0.00"),
        "{v}"
    );
    // Rule 7: a secret.
    let key = format!("sk-ant-{}", "b".repeat(24));
    let v = f.propose(
        &add("projects/shop/work-log/key.md"),
        &format!("key {key}\n"),
    );
    assert_eq!(
        kept_reason(&v),
        "it looks like it holds a secret or personal data"
    );
    // Every one of them is still a pending proposal and nothing was written.
    assert_eq!(f.b.join("inbox").read_dir().unwrap().count(), 5);
    assert_eq!(git(&f.b, &["status", "--porcelain"]), "?? inbox/\n");
    assert!(!f.exists("projects/shop/ideas.md"));
}

#[test]
fn the_same_bodies_pass_when_the_limits_allow_them() {
    let f = fx(
        "[auto_approve]\nenabled = true\nmax_bytes = 500\nmax_conflict_score = 1.0\npaths = [\"**\"]\n",
    );
    let v = f.propose(&add("projects/shop/work-log/refunds.md"), REFUNDS);
    assert_eq!(v["auto"]["approved"], true, "{v}");
    let v = f.propose(&add("projects/shop/ideas.md"), ORCHESTRA);
    assert_eq!(v["auto"]["approved"], true, "{v}");
}

#[test]
fn the_always_manual_cases_stay_in_the_inbox_whatever_the_config_says() {
    let f = fx("[auto_approve]\nenabled = true\npaths = [\"**\"]\nmax_conflict_score = 1.0\n");
    let manual = |args: &[&str], body: &str, reason: &str| {
        let v = f.propose(args, body);
        assert_eq!(kept_reason(&v), reason, "{args:?}");
        assert!(f.exists(&format!("inbox/{}.md", id_of(&v))), "{args:?}");
    };
    manual(&add("ME.md"), CATS, "ME.md and me/ always need your review");
    manual(
        &add("me/new-habit.md"),
        BASIL,
        "ME.md and me/ always need your review",
    );
    manual(
        &add("projects/shop/decisions/0001.md"),
        MARATHON,
        "decisions/ always needs your review",
    );
    manual(
        &["--op", "invalidate", "--target", "projects/shop/deploy.md"],
        "",
        "invalidate and supersede always need your review",
    );
    manual(
        &[
            "--op",
            "supersede",
            "--target",
            "projects/shop/work-log/new.md",
            "--supersedes",
            "projects/shop/deploy.md",
        ],
        ORCHESTRA,
        "invalidate and supersede always need your review",
    );
    manual(
        &add("projects/shop/work-log/fm.md"),
        "---\nprivate: true\n---\nGlaciers carve wide valleys.\n",
        "the body starts with a frontmatter block",
    );
    manual(
        &[
            "--op",
            "update",
            "--target",
            "projects/shop/work-log/pinned.md",
        ],
        "# Pinned\n\n- Glaciers carve wide valleys over thousands of years.\n- Mountains rise slowly.\n",
        "it touches a protected note",
    );
    // A private note that is similar blocks, and the answer does not say which note or why.
    let v = f.propose(
        &add("projects/shop/work-log/reef.md"),
        "Check the salinity of the reef aquarium tank every Sunday morning.\n",
    );
    let r = kept_reason(&v);
    assert_eq!(r, "a similar note needs your review");
    assert!(!r.contains("aquarium") && !r.contains("private"));
    assert!(!v.to_string().contains("aquarium.md"), "{v}");
    // The private note itself cannot even be named by an agent.
    f.propose_cmd(
        &["--op", "update", "--target", "projects/shop/aquarium.md"],
        "x\n",
    )
    .assert()
    .code(2);
    assert!(!f.exists("ME.md") && !f.exists("projects/shop/work-log/reef.md"));
}

#[test]
fn without_the_model_nothing_is_approved() {
    let f = fx_with(ON, false);
    let text = f.propose_text(&add("projects/shop/work-log/a.md"), CATS);
    assert!(
        text.contains("kept for review: similarity scores are not available (no model)"),
        "{text}"
    );
    assert!(!f.exists("projects/shop/work-log/a.md"));
}

#[test]
fn a_brain_outside_git_keeps_everything_for_review() {
    let f = fx(ON);
    fs::remove_dir_all(f.b.join(".git")).unwrap();
    let v = f.propose(&add("projects/shop/work-log/a.md"), CATS);
    assert_eq!(
        kept_reason(&v),
        "the brain is not a git repository, so a change could not be undone"
    );
}

#[test]
fn a_failure_while_approving_leaves_the_proposal_queued_and_says_so() {
    let f = fx(ON);
    // `work-log` under another project is a file, so its notes cannot be written.
    fs::create_dir_all(f.b.join("projects/blocked")).unwrap();
    fs::write(f.b.join("projects/blocked/work-log"), "not a folder\n").unwrap();
    f.commit_all("blocker");
    let out = f.propose_text(&add("projects/blocked/work-log/a.md"), CATS);
    assert!(out.starts_with("proposed inbox/"), "{out}");
    assert!(
        out.contains("kept for review: could not approve it automatically"),
        "{out}"
    );
    let inbox: Vec<_> = fs::read_dir(f.b.join("inbox")).unwrap().flatten().collect();
    assert_eq!(inbox.len(), 1);
    assert!(!f.exists("projects/blocked/work-log/a.md"));
}

#[cfg(unix)]
#[test]
fn a_commit_that_fails_after_the_notes_are_written_leaves_the_proposal_queued() {
    use std::os::unix::fs::PermissionsExt;
    let f = fx(ON);
    let hook = f.b.join(".git/hooks/pre-commit");
    fs::write(
        &hook,
        "#!/bin/sh\ngit diff --cached --name-only | grep -q '^projects/' && exit 1\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let out = f.propose_text(&add("projects/shop/work-log/a.md"), CATS);
    assert!(
        out.contains("kept for review: could not approve it automatically"),
        "{out}"
    );
    assert_eq!(
        fs::read_dir(f.b.join("inbox")).unwrap().flatten().count(),
        1
    );
    // No auto commit exists, so the digest is empty and there is nothing to undo.
    assert!(!f.inbox(&[]).contains("auto-approved"));
}

#[cfg(unix)]
#[test]
fn a_proposal_commit_that_fails_is_unstaged_and_the_proposal_stays() {
    use std::os::unix::fs::PermissionsExt;
    let f = fx(ON);
    let hook = f.b.join(".git/hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let out = f.propose_text(&add("projects/shop/work-log/a.md"), CATS);
    assert!(
        out.contains("kept for review: could not approve it automatically"),
        "{out}"
    );
    assert!(out.contains("could not commit the proposal"), "{out}");
    assert!(git(&f.b, &["status", "--porcelain"]).starts_with("?? inbox/"));
    // A later manual review still works: the file was not left staged.
    fs::remove_file(&hook).unwrap();
    let id = fs::read_dir(f.b.join("inbox"))
        .unwrap()
        .flatten()
        .next()
        .unwrap()
        .file_name();
    let id = id.to_string_lossy().trim_end_matches(".md").to_string();
    f.sb.cmd()
        .arg("--brain")
        .arg(&f.b)
        .args(["review", &id, "--approve", "--yes-i-am-faisal"])
        .assert()
        .success();
    assert!(f.exists("projects/shop/work-log/a.md"));
}

#[test]
fn undo_by_something_that_is_not_the_owner_is_refused() {
    let f = fx(ON);
    let id = id_of(&f.propose(&add("projects/shop/work-log/a.md"), CATS));
    let head = f.head("%H");
    for harness in [None, Some("codex")] {
        let mut c = f.sb.cmd();
        if let Some(h) = harness {
            c.env("FBRAIN_HARNESS", h);
        }
        c.arg("--brain")
            .arg(&f.b)
            .args(["undo", &id])
            .assert()
            .code(3)
            .stderr(format!("{GUARD}\n"));
    }
    assert_eq!(f.head("%H"), head);
    assert!(f.exists("projects/shop/work-log/a.md"));
}

#[test]
fn undo_reverts_the_change_and_puts_the_proposal_back_in_the_inbox() {
    let f = fx(ON);
    let id = id_of(&f.propose(&add("projects/shop/work-log/a.md"), CATS));
    let auto = f.head("%H");
    assert!(!f.exists(&format!("inbox/{id}.md")));
    let out = f.undo(&id).success().get_output().stdout.clone();
    let sha7 = git(&f.b, &["rev-parse", "--short=7", "HEAD"]);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        format!("undone {id} ({})\n", sha7.trim())
    );
    assert!(!f.exists("projects/shop/work-log/a.md"));
    assert!(f.exists(&format!("inbox/{id}.md")));
    assert_eq!(f.head("%s").trim(), format!("undo {id}"));
    assert!(f.head("%B").contains(&format!("fbrain-undo: {auto}")));
    assert_eq!(git(&f.b, &["status", "--porcelain"]), "");
    // It is a pending proposal again, with its original content, and no longer in the digest.
    let text = f.inbox(&[]);
    assert!(
        text.starts_with(&id) && !text.contains("auto-approved"),
        "{text}"
    );
    f.undo(&id)
        .code(1)
        .stderr(format!("{id} was already undone\n"));
    // The restored proposal is a normal one.
    f.sb.cmd()
        .arg("--brain")
        .arg(&f.b)
        .args(["review", &id, "--approve", "--yes-i-am-faisal"])
        .assert()
        .success();
    assert!(f.read("projects/shop/work-log/a.md").ends_with(CATS));
}

#[test]
fn undo_of_an_update_restores_the_old_text() {
    let f = fx(ON);
    let before = f.read(LOG);
    let id = id_of(&f.propose(
        &["--op", "update", "--target", LOG],
        "# Work log\n\n- Monday: the build was fixed.\n- Tuesday: cats.\n",
    ));
    assert_ne!(f.read(LOG), before);
    f.undo(&id).success();
    assert_eq!(f.read(LOG), before);
    assert!(f.exists(&format!("inbox/{id}.md")));
}

#[test]
fn undo_is_refused_for_an_unknown_id_and_for_a_manual_approval() {
    let f = fx(ON);
    f.undo("nope")
        .code(1)
        .stderr("no auto-approved change for proposal nope\n");
    // A proposal the owner approved is not an auto commit.
    let v = f.propose(&add("projects/shop/ideas.md"), ORCHESTRA);
    let id = id_of(&v);
    f.sb.cmd()
        .arg("--brain")
        .arg(&f.b)
        .args(["review", &id, "--approve", "--yes-i-am-faisal"])
        .assert()
        .success();
    let head = f.head("%H");
    f.undo(&id)
        .code(1)
        .stderr(format!("no auto-approved change for proposal {id}\n"));
    assert_eq!(f.head("%H"), head);
}

#[test]
fn undo_after_the_window_is_refused() {
    let f = fx(ON);
    let mut c = f.propose_cmd(&add("projects/shop/work-log/a.md"), BASIL);
    c.env("GIT_COMMITTER_DATE", "2020-01-01T12:00:00Z")
        .arg("--json");
    let v: Value = serde_json::from_slice(&c.assert().success().get_output().stdout).unwrap();
    let id = id_of(&v);
    assert_eq!(v["auto"]["approved"], true);
    let head = f.head("%H");
    let out = f.undo(&id).code(1).get_output().stderr.clone();
    let err = String::from_utf8(out).unwrap();
    assert!(
        err.starts_with(&format!("{id} was approved "))
            && err.contains("changes can be undone for 7 days"),
        "{err}"
    );
    assert_eq!(f.head("%H"), head);
    assert!(f.exists("projects/shop/work-log/a.md"));
    // Too old to be in the digest as well.
    assert!(!f.inbox(&[]).contains("auto-approved"));
}

#[test]
fn the_undo_window_follows_undo_days() {
    let f = fx("[auto_approve]\nenabled = true\nundo_days = 1\n");
    let mut c = f.propose_cmd(&add("projects/shop/work-log/a.md"), BASIL);
    let two_days_ago = "2020-01-01T12:00:00Z";
    c.env("GIT_COMMITTER_DATE", two_days_ago).arg("--json");
    let v: Value = serde_json::from_slice(&c.assert().success().get_output().stdout).unwrap();
    f.undo(&id_of(&v)).code(1).stderr(predicates::str::contains(
        "changes can be undone for 1 days",
    ));
}

#[test]
fn a_later_edit_that_does_not_revert_cleanly_refuses_and_changes_nothing() {
    let f = fx(ON);
    let up = ["--op", "update", "--target", LOG];
    let id = id_of(&f.propose(
        &up,
        "# Work log\n\n- Monday: the build was fixed.\n- Tuesday: cats.\n",
    ));
    // The owner appends after it.
    let mut text = f.read(LOG);
    text.push_str("- Wednesday: a later edit.\n");
    fs::write(f.b.join(LOG), &text).unwrap();
    f.commit_all("later edit");
    let head = f.head("%H");
    let err = String::from_utf8(f.undo(&id).code(1).get_output().stderr.clone()).unwrap();
    assert!(
        err.starts_with(&format!(
            "cannot undo {id}: a later change to the same notes does not revert cleanly"
        )),
        "{err}"
    );
    assert!(err.contains("nothing was changed"), "{err}");
    assert_eq!(f.head("%H"), head);
    assert_eq!(f.read(LOG), text);
    assert_eq!(git(&f.b, &["status", "--porcelain"]), "");
    assert!(!f.exists(&format!("inbox/{id}.md")));
    // Still in the digest: nothing was undone.
    assert!(f.inbox(&[]).contains("auto-approved"));
}

#[test]
fn a_later_edit_of_an_added_note_also_refuses_cleanly() {
    let f = fx(ON);
    let id = id_of(&f.propose(&add("projects/shop/work-log/a.md"), CATS));
    let mut text = f.read("projects/shop/work-log/a.md");
    text.push_str("More.\n");
    fs::write(f.b.join("projects/shop/work-log/a.md"), &text).unwrap();
    f.commit_all("edit");
    let head = f.head("%H");
    f.undo(&id).code(1);
    assert_eq!(f.head("%H"), head);
    assert_eq!(f.read("projects/shop/work-log/a.md"), text);
    assert_eq!(git(&f.b, &["status", "--porcelain"]), "");
    assert!(!f.exists(&format!("inbox/{id}.md")));
}

#[test]
fn uncommitted_changes_to_the_note_refuse_the_undo_untouched() {
    let f = fx(ON);
    let id = id_of(&f.propose(&add("projects/shop/work-log/a.md"), CATS));
    let mut text = f.read("projects/shop/work-log/a.md");
    text.push_str("unsaved edit\n");
    fs::write(f.b.join("projects/shop/work-log/a.md"), &text).unwrap();
    let head = f.head("%H");
    let err = String::from_utf8(f.undo(&id).code(1).get_output().stderr.clone()).unwrap();
    assert!(
        err.starts_with(&format!("cannot undo {id}: uncommitted changes in ")),
        "{err}"
    );
    assert_eq!(f.head("%H"), head);
    assert_eq!(f.read("projects/shop/work-log/a.md"), text);
}

#[test]
fn the_digest_lists_new_entries_until_the_owner_looks_and_drops_undone_ones() {
    let f = fx(ON);
    let a = f.propose(&add("projects/shop/work-log/a.md"), CATS);
    let (id_a, sha_a) = (id_of(&a), a["auto"]["commit"].as_str().unwrap().to_string());
    let kept = id_of(&f.propose(&add("projects/shop/ideas.md"), MARATHON));

    let text = f.inbox(&[]);
    let mut lines = text.lines();
    assert!(lines.next().unwrap().starts_with(&kept), "{text}");
    assert_eq!(
        lines.next().unwrap(),
        "auto-approved (undo within 7 days):",
        "{text}"
    );
    assert_eq!(
        lines.next().unwrap(),
        format!(
            "  {id_a}  projects/shop/work-log/a.md  rules {RULES}  model none  {}  7 days left  new",
            &sha_a[..7]
        )
    );
    assert!(lines.next().is_none());
    // Looking without being the owner does not move the mark.
    assert!(f.inbox(&[]).contains("7 days left  new"));

    // The owner's look does, and only later entries are new again.
    f.inbox(&["--yes-i-am-faisal"]);
    assert!(!f.inbox(&[]).contains("  new"));
    std::thread::sleep(std::time::Duration::from_millis(1200));
    let b = f.propose(&add("projects/shop/work-log/b.md"), BASIL);
    let text = f.inbox(&[]);
    let line_of = |id: &str| text.lines().find(|l| l.contains(id)).unwrap().to_string();
    assert!(line_of(&id_of(&b)).ends_with("  new"), "{text}");
    assert!(!line_of(&id_a).ends_with("  new"), "{text}");

    // JSON: an object with both lists.
    let v: Value = serde_json::from_str(&f.inbox(&["--json"])).unwrap();
    assert_eq!(v["pending"].as_array().unwrap().len(), 1);
    let entries = v["auto_approved"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    let e = entries.iter().find(|e| e["id"] == id_a.as_str()).unwrap();
    assert_eq!(e["path"], "projects/shop/work-log/a.md");
    assert_eq!(e["model"], "none");
    assert_eq!(e["sha"], sha_a.as_str());
    assert_eq!(e["days_left"], 7);
    assert_eq!(e["new"], false);
    assert_eq!(e["rules"].as_array().unwrap().len(), 8);

    // An undone entry disappears.
    f.undo(&id_a).success();
    let text = f.inbox(&[]);
    assert!(text.contains(&id_of(&b)), "{text}");
    // It is pending again, and no longer listed under auto-approved.
    assert!(
        !text
            .lines()
            .any(|l| l.contains(&id_a) && l.contains("rules")),
        "{text}"
    );
    assert!(text.lines().next().unwrap().contains(&id_a), "{text}");
}

#[test]
fn the_new_mark_lives_outside_the_brain() {
    let f = fx(ON);
    f.propose(&add("projects/shop/work-log/a.md"), CATS);
    f.inbox(&["--yes-i-am-faisal"]);
    assert_eq!(git(&f.b, &["status", "--porcelain"]), "");
    let seen = f.sb.root.join("cache/inbox-seen");
    assert_eq!(fs::read_dir(seen).unwrap().count(), 1);
}

#[test]
fn the_inbox_json_stays_a_plain_list_while_auto_approval_is_not_in_use() {
    let f = fx_with("", false);
    f.propose(&add("projects/shop/work-log/a.md"), CATS);
    let v: Value = serde_json::from_str(&f.inbox(&["--json"])).unwrap();
    assert!(v.is_array() && v.as_array().unwrap().len() == 1, "{v}");
    let on = fx_with(ON, false);
    let v: Value = serde_json::from_str(&on.inbox(&["--json"])).unwrap();
    assert_eq!(v["pending"].as_array().unwrap().len(), 0);
    assert_eq!(v["auto_approved"].as_array().unwrap().len(), 0);
}

fn user_llm(f: &Fx, url: &str) {
    fs::write(
        f.sb.config_dir().join("config.toml"),
        format!("[llm]\nprovider = \"openai\"\nbase_url = \"{url}\"\nmodel = \"m1\"\n"),
    )
    .unwrap();
}

fn answer(text: &str) -> (u16, String) {
    (
        200,
        serde_json::json!({"choices": [{"message": {"role": "assistant", "content": text}}]})
            .to_string(),
    )
}

const APPROVE: &str = "{\"verdict\":\"approve\",\"reason\":\"a plain log line\"}";

#[test]
fn a_model_that_approves_is_recorded_and_sees_the_proposal_and_never_a_private_note() {
    let f = fx(ON);
    let stub = common::StubProvider::start(vec![answer(APPROVE)]);
    user_llm(&f, &stub.url());
    let v = f.propose(&add("projects/shop/work-log/a.md"), MARATHON);
    assert_eq!(v["auto"]["approved"], true, "{v}");
    assert_eq!(v["auto"]["model"], "approve");
    let msg = f.head("%B");
    assert!(
        msg.contains(&format!("fbrain-auto: rules={RULES}; model=approve\n")),
        "{msg}"
    );
    let seen = stub.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].path, "/chat/completions");
    let body = seen[0].body.to_string();
    assert!(
        body.contains("marathon route") && body.contains("strict JSON"),
        "{body}"
    );
    assert!(
        !body.contains("salinity") && !body.contains("Aquarium"),
        "{body}"
    );
    // The digest shows the verdict.
    assert!(f.inbox(&[]).contains("model approve"));
}

#[test]
fn anything_but_a_clean_approve_from_the_model_keeps_the_proposal() {
    for (reply, why) in [
        (
            answer("{\"verdict\":\"review\",\"reason\":\"repeats the deploy note\"}"),
            "the model asks for a review: repeats the deploy note",
        ),
        (
            answer("Looks fine to me."),
            "the model check gave no clear answer",
        ),
        (
            answer(&format!("```json\n{APPROVE}\n```")),
            "the model check gave no clear answer",
        ),
        (
            (500, "{\"error\":\"boom\"}".to_string()),
            "the model check failed: ",
        ),
    ] {
        let f = fx(ON);
        let stub = common::StubProvider::start(vec![reply]);
        user_llm(&f, &stub.url());
        let v = f.propose(&add("projects/shop/work-log/a.md"), BASIL);
        let r = kept_reason(&v);
        assert!(r.starts_with(why), "{r}");
        assert!(f.exists(&format!("inbox/{}.md", id_of(&v))));
        assert!(!f.exists("projects/shop/work-log/a.md"));
        assert_eq!(stub.requests().len(), 1);
    }
}

#[test]
fn a_model_that_does_not_answer_in_time_keeps_the_proposal() {
    let f = fx(ON);
    // A server that accepts and never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    user_llm(&f, &format!("http://{}", silent.local_addr().unwrap()));
    let mut c = f.propose_cmd(&add("projects/shop/work-log/a.md"), BASIL);
    c.env("FBRAIN_TEST_AUTO_MODEL_TIMEOUT_MS", "400")
        .arg("--json");
    let v: Value = serde_json::from_slice(&c.assert().success().get_output().stdout).unwrap();
    assert!(
        kept_reason(&v).starts_with("the model check failed: "),
        "{v}"
    );
    assert!(f.exists(&format!("inbox/{}.md", id_of(&v))));
}

#[test]
fn a_remote_endpoint_over_plain_http_is_refused_and_keeps_the_proposal() {
    let f = fx(ON);
    user_llm(&f, "http://example.com/v1");
    let v = f.propose(&add("projects/shop/work-log/a.md"), BASIL);
    let r = kept_reason(&v);
    assert!(
        r.starts_with("the model check could not start: ") && r.contains("uses http"),
        "{r}"
    );
}

#[test]
fn model_check_off_or_no_llm_table_never_asks_a_model() {
    let f = fx("[auto_approve]\nenabled = true\nmodel_check = \"off\"\n");
    let stub = common::StubProvider::start(vec![answer("no")]);
    user_llm(&f, &stub.url());
    let v = f.propose(&add("projects/shop/work-log/a.md"), BASIL);
    assert_eq!(v["auto"]["approved"], true, "{v}");
    assert_eq!(v["auto"]["model"], "none");
    assert!(stub.requests().is_empty());
    // A rule that fails keeps the proposal without asking, too.
    let on = fx(ON);
    let stub = common::StubProvider::start(vec![answer(APPROVE)]);
    user_llm(&on, &stub.url());
    let v = on.propose(&add("ME.md"), BASIL);
    assert_eq!(kept_reason(&v), "ME.md and me/ always need your review");
    assert!(stub.requests().is_empty());
}

#[test]
fn a_bad_auto_approve_table_is_an_error_not_a_default() {
    for (cfg, want) in [
        (
            "[auto_approve]\nops = [\"invalidate\"]\n",
            "never approved automatically",
        ),
        ("[auto_approve]\ncolour = 1\n", "unknown field"),
        (
            "[auto_approve]\nmax_bytes = 0\n",
            "max_bytes must be at least 1",
        ),
        ("[auto_approve]\nmodel_check = \"x\"\n", "model_check"),
    ] {
        let f = fx_with(cfg, false);
        f.propose_cmd(&add("projects/shop/work-log/a.md"), CATS)
            .assert()
            .code(1)
            .stderr(predicates::str::contains(want));
        assert!(!f.exists("inbox"), "{cfg}");
    }
}
