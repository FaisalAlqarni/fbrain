//! `fbrain onboard` and `fbrain interview` with an `[llm]` provider: consent and the map step,
//! against a local stub that speaks both provider shapes.
mod common;

use common::{claude_user, commit_all, write, write_claude_log, Sandbox, StubProvider};
use serde_json::json;
use std::fs;
use std::path::PathBuf;

struct Fx {
    sb: Sandbox,
    brain: PathBuf,
    repo: PathBuf,
}

/// A registered brain and a repo `shop` with a README.
fn fx() -> Fx {
    let sb = Sandbox::new();
    let brain = sb.root.join("brain");
    sb.cmd()
        .args(["init", "--no-model"])
        .arg(&brain)
        .assert()
        .success();
    let repo = sb.root.join("shop");
    write(&repo, "README.md", "Shop sells tea.\n");
    common::git(&repo, &["init", "-q"]);
    commit_all(&repo, "add readme");
    Fx { sb, brain, repo }
}

fn config_file(fx: &Fx) -> PathBuf {
    fx.sb.config_dir().join("config.toml")
}

/// Appends an `[llm]` table to the user config.
fn llm(fx: &Fx, provider: &str, url: &str, extra: &str) {
    let mut text = fs::read_to_string(config_file(fx)).unwrap_or_default();
    text.push_str(&format!(
        "\n[llm]\nprovider = \"{provider}\"\nbase_url = \"{url}\"\nmodel = \"m1\"\n{extra}\n"
    ));
    fs::write(config_file(fx), text).unwrap();
}

/// A key built at runtime, never a literal.
fn key(tag: &str) -> String {
    format!("{}{}", "test-key-", tag.repeat(3))
}

fn openai(text: &str) -> (u16, String) {
    (
        200,
        json!({"choices": [{"message": {"role": "assistant", "content": text}}]}).to_string(),
    )
}

fn anthropic(text: &str) -> (u16, String) {
    (
        200,
        json!({"content": [{"type": "text", "text": text}]}).to_string(),
    )
}

fn many(r: (u16, String)) -> Vec<(u16, String)> {
    vec![r; 30]
}

fn interview(fx: &Fx) -> assert_cmd::Command {
    let mut c = fx.sb.cmd();
    c.args(["interview", "shop", "--repo"]).arg(&fx.repo);
    c
}

fn sessions_fixture(fx: &Fx) {
    write_claude_log(
        &fx.sb,
        "-shop/a.jsonl",
        &[claude_user(
            fx.repo.to_str().unwrap(),
            "aaaaaaaa-1",
            "use tabs",
        )],
    );
}

fn bodies(stub: &StubProvider) -> Vec<String> {
    stub.requests().iter().map(|r| r.body.to_string()).collect()
}

fn text(out: &std::process::Output) -> (String, String) {
    (
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn fbrain_init_keeps_the_llm_table_and_its_mode() {
    let fx = fx();
    let k = key("a");
    let cfg = config_file(&fx);
    let before = fs::read_to_string(&cfg).unwrap();
    fs::write(
        &cfg,
        format!(
            "# mine\n{before}\n[llm]\nprovider = \"openai\"\nmodel = \"m1\"\napi_key = \"{k}\"\n"
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&cfg, fs::Permissions::from_mode(0o600)).unwrap();
    }
    fx.sb
        .cmd()
        .args(["init", "--no-model"])
        .arg(fx.sb.root.join("second"))
        .assert()
        .success();
    let after = fs::read_to_string(&cfg).unwrap();
    assert!(after.contains("# mine"), "{after}");
    assert!(after.contains("[llm]") && after.contains("provider = \"openai\""));
    assert!(after.contains(&format!("api_key = \"{k}\"")), "{after}");
    assert!(after.contains("name = \"second\""), "{after}");
    assert!(after.contains("name = \"brain\""), "{after}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&cfg).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn remote_consent_q_sends_nothing() {
    let fx = fx();
    let stub = StubProvider::start(many(openai("s")));
    llm(
        &fx,
        "openai",
        &stub.url(),
        &format!("api_key = \"{}\"", key("b")),
    );
    let out = interview(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin("q\n")
        .output()
        .unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("stopped; nothing was sent"), "{err}");
    assert!(stub.requests().is_empty());
}

#[test]
fn remote_consent_starts_with_sessions_unticked() {
    let fx = fx();
    sessions_fixture(&fx);
    let stub = StubProvider::start(many(openai("s")));
    llm(
        &fx,
        "openai",
        &stub.url(),
        &format!("api_key = \"{}\"", key("b")),
    );
    let out = interview(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin("\n")
        .output()
        .unwrap();
    let (_, err) = text(&out);
    assert!(out.status.success(), "{err}");
    assert!(
        err.contains(&format!("fbrain will send these to {} (m1):", stub.url())),
        "{err}"
    );
    assert!(
        err.lines()
            .any(|l| l.contains("[x]") && l.contains("docs:shop")),
        "{err}"
    );
    assert!(
        err.lines()
            .any(|l| l.contains("[ ]") && l.contains("sessions:shop")),
        "{err}"
    );
    let b = bodies(&stub);
    assert!(b.iter().any(|b| b.contains("Shop sells tea.")));
    assert!(!b.iter().any(|b| b.contains("use tabs")));
}

#[test]
fn toggling_a_number_includes_that_source() {
    let fx = fx();
    sessions_fixture(&fx);
    let stub = StubProvider::start(many(openai("s")));
    llm(
        &fx,
        "openai",
        &stub.url(),
        &format!("api_key = \"{}\"", key("b")),
    );
    // The list is printed first; find the number by running a dry `q` run.
    let probe = interview(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin("q\n")
        .output()
        .unwrap();
    let (_, err) = text(&probe);
    let n = err
        .lines()
        .find(|l| l.contains("sessions:shop"))
        .and_then(|l| l.trim().split('.').next())
        .unwrap_or_else(|| panic!("no sessions line in {err}"))
        .to_string();
    let out = interview(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin(format!("{n}\n\n"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    assert!(bodies(&stub).iter().any(|b| b.contains("use tabs")));
}

#[test]
fn a_local_endpoint_skips_the_prompt() {
    let fx = fx();
    let stub = StubProvider::start(many(openai("s")));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("").output().unwrap();
    let (o, err) = text(&out);
    assert!(out.status.success(), "{err}");
    assert!(!err.contains("Type a number"), "{err}");
    let n = stub.requests().len();
    assert!(n > 0);
    assert!(
        o.trim_end()
            .ends_with("proposals made: 0; run fbrain review"),
        "{o}"
    );
}

#[test]
fn the_second_run_requests_only_new_chunks() {
    let fx = fx();
    let stub = StubProvider::start(many(openai("s")));
    llm(&fx, "openai", &stub.url(), "");
    assert!(interview(&fx)
        .write_stdin("")
        .output()
        .unwrap()
        .status
        .success());
    let first = stub.requests().len();
    assert!(first > 0);
    let out = interview(&fx).write_stdin("").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    // Only the interview turn is new.
    assert_eq!(stub.requests().len(), first + 1);
}

#[test]
fn openai_request_shape() {
    let fx = fx();
    let stub = StubProvider::start(many(openai("s")));
    llm(&fx, "openai", &stub.url(), "api_key_env = \"FB_KEY\"");
    let out = interview(&fx)
        .env("FB_KEY", "k1")
        .write_stdin("")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let r = &stub.requests()[0];
    assert_eq!(r.path, "/chat/completions");
    assert_eq!(r.header("authorization"), Some("Bearer k1"));
    assert_eq!(r.body["messages"][0]["role"], "system");
    assert_eq!(r.body["model"], "m1");
}

#[test]
fn anthropic_request_shape() {
    let fx = fx();
    let stub = StubProvider::start(many(anthropic("s")));
    llm(&fx, "anthropic", &stub.url(), "api_key = \"k2\"");
    let out = interview(&fx).write_stdin("").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let r = &stub.requests()[0];
    assert_eq!(r.path, "/v1/messages");
    assert_eq!(r.header("x-api-key"), Some("k2"));
    assert_eq!(r.header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(r.body["max_tokens"], 4096);
}

#[test]
fn a_failing_endpoint_names_status_not_key() {
    let fx = fx();
    let k = key("c");
    let stub = StubProvider::start(vec![(500, "boom".to_string())]);
    llm(&fx, "openai", &stub.url(), &format!("api_key = \"{k}\""));
    let out = interview(&fx).write_stdin("").output().unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains(&format!("{} answered 500: boom", stub.url())),
        "{err}"
    );
    assert!(!err.contains(&k), "{err}");
}

#[test]
fn llm_in_the_brain_config_is_refused() {
    let fx = fx();
    let stub = StubProvider::start(many(openai("s")));
    llm(&fx, "openai", &stub.url(), "");
    let bc = fx.brain.join(".fbrain.toml");
    let mut t = fs::read_to_string(&bc).unwrap();
    t.push_str("\n[llm]\nprovider = \"openai\"\nmodel = \"m\"\n");
    fs::write(&bc, t).unwrap();
    let out = interview(&fx).write_stdin("").output().unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        err.trim_end(),
        format!(
            "[llm] is not allowed in {}, which is committed to git; move it to {}",
            bc.display(),
            config_file(&fx).display()
        )
    );
    assert!(stub.requests().is_empty());
}

#[test]
fn a_remote_endpoint_without_a_key_is_refused() {
    let fx = fx();
    let stub = StubProvider::start(many(openai("s")));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin("\n")
        .output()
        .unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains(&format!("no API key for {}:", stub.url())),
        "{err}"
    );
    assert!(stub.requests().is_empty());
}

#[cfg(unix)]
#[test]
fn a_readable_config_with_a_key_warns() {
    use std::os::unix::fs::PermissionsExt;
    let fx = fx();
    let stub = StubProvider::start(many(openai("s")));
    llm(
        &fx,
        "openai",
        &stub.url(),
        &format!("api_key = \"{}\"", key("d")),
    );
    let cfg = config_file(&fx);
    fs::set_permissions(&cfg, fs::Permissions::from_mode(0o644)).unwrap();
    let out = interview(&fx).write_stdin("").output().unwrap();
    let (_, err) = text(&out);
    let p = cfg.display();
    assert!(
        err.contains(&format!(
            "warning: {p} holds an API key and other users can read it; run chmod 600 {p}"
        )),
        "{err}"
    );
}

#[test]
fn onboard_summarises_every_repo_for_me_and_for_each_project() {
    let fx = fx();
    let other = fx.sb.root.join("kiosk");
    write(&other, "README.md", "Kiosk prints tickets.\n");
    common::git(&other, &["init", "-q"]);
    commit_all(&other, "add readme");
    let stub = StubProvider::start(many(openai("s")));
    llm(&fx, "openai", &stub.url(), "");
    let out = fx
        .sb
        .cmd()
        .arg("onboard")
        .arg("--repo")
        .arg(&fx.repo)
        .arg("--repo")
        .arg(&other)
        .write_stdin("/next\n/next\n/next\n")
        .output()
        .unwrap();
    let (o, err) = text(&out);
    assert!(out.status.success(), "{err}");
    // One loop per scope: Me, then each project.
    assert_eq!(loop_requests(&stub).len(), 3, "{err}");
    // A chunk the Me pass cached is not requested again for its project: no two summarise
    // requests (the ones without tools) are alike.
    let sums: Vec<String> = stub
        .requests()
        .iter()
        .filter(|r| r.body.get("tools").is_none())
        .map(|r| r.body.to_string())
        .collect();
    assert!(!sums.is_empty(), "{o}");
    let unique: std::collections::HashSet<_> = sums.iter().collect();
    assert_eq!(unique.len(), sums.len(), "{o}");
    for needle in ["Shop sells tea.", "Kiosk prints tickets."] {
        assert!(bodies(&stub).iter().any(|b| b.contains(needle)), "{needle}");
    }
}

#[test]
fn a_base_url_that_is_not_http_is_refused() {
    for (url, want) in [
        ("localhost:11434/v1", "base_url is not a valid"),
        ("ftp://localhost", "base_url ftp://localhost is not a valid"),
        (
            "http://u:p@localhost",
            "base_url http://localhost is not a valid",
        ),
        (
            "http://localhost/?k=v",
            "base_url http://localhost is not a valid",
        ),
        (
            "https://user:PW1234@host.example:8443/v1/x?key=PW1234#PW1234",
            "base_url https://host.example:8443 is not a valid",
        ),
    ] {
        let fx = fx();
        llm(&fx, "openai", url, "api_key = \"k\"");
        let out = interview(&fx).write_stdin("").output().unwrap();
        let (_, err) = text(&out);
        assert_eq!(out.status.code(), Some(1), "{url}: {err}");
        assert!(
            err.contains(&format!("{want} http or https URL")),
            "{url}: {err}"
        );
        assert!(!err.contains("PW1234") && !err.contains("/v1/x"), "{err}");
    }
}

#[test]
fn plain_http_to_a_remote_host_is_refused() {
    let fx = fx();
    llm(
        &fx,
        "openai",
        "http://api.example.com/v1/x",
        "api_key = \"k\"",
    );
    let out = interview(&fx).write_stdin("").output().unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains("base_url http://api.example.com uses http; use https for a remote endpoint"),
        "{err}"
    );
}

#[test]
fn a_redirect_is_an_error_and_is_not_followed() {
    let fx = fx();
    let stub = StubProvider::start(vec![(302, String::new()), openai("s")]);
    llm(&fx, "openai", &stub.url(), "api_key = \"k\"");
    let out = interview(&fx).write_stdin("").output().unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains(&format!(
            "{} answered 302: redirects are not followed",
            stub.url()
        )),
        "{err}"
    );
    assert_eq!(stub.requests().len(), 1);
}

#[test]
fn a_config_syntax_error_does_not_print_the_key() {
    let fx = fx();
    let k = key("e");
    let mut t = fs::read_to_string(config_file(&fx)).unwrap_or_default();
    t.push_str(&format!(
        "\n[llm]\nprovider = \"openai\"\nmodel = \"m\"\napi_key = {k}\n"
    ));
    fs::write(config_file(&fx), t).unwrap();
    let out = interview(&fx).write_stdin("").output().unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("line"), "{err}");
    assert!(!err.contains(&k), "{err}");
}

#[test]
fn a_wrong_typed_value_is_not_echoed() {
    let fx = fx();
    let k = key("f");
    llm(
        &fx,
        "openai",
        "http://127.0.0.1:9",
        &format!("chunk_tokens = \"{k}\""),
    );
    let out = interview(&fx).write_stdin("").output().unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("invalid type"), "{err}");
    assert!(!err.contains(&k), "{err}");
}

#[test]
fn an_unknown_field_name_is_not_echoed() {
    let fx = fx();
    let k = key("g");
    let stub = StubProvider::start(many(openai("s")));
    llm(&fx, "openai", &stub.url(), &format!("{k} = 1"));
    let out = interview(&fx).write_stdin("").output().unwrap();
    assert!(!text(&out).1.contains(&k), "{}", text(&out).1);
}

// The loop: the stub answers the summarise requests first, then the loop turns.

/// Summarise requests for the `shop` project scope: one docs chunk and one git chunk.
const SHOP_CHUNKS: usize = 2;

fn openai_call(name: &str, args: serde_json::Value) -> (u16, String) {
    (
        200,
        json!({"choices": [{"message": {"role": "assistant", "content": null, "tool_calls": [
            {"id": "call_1", "type": "function",
             "function": {"name": name, "arguments": args.to_string()}}]}}]})
        .to_string(),
    )
}

fn anthropic_call(name: &str, args: serde_json::Value) -> (u16, String) {
    (
        200,
        json!({"content": [{"type": "tool_use", "id": "tu_1", "name": name, "input": args}]})
            .to_string(),
    )
}

fn brief_args(target: &str) -> serde_json::Value {
    json!({"op": "add", "target": target, "body": "# Shop\n\nShop sells tea.\n",
           "rationale": "from the readme", "source": "README.md"})
}

/// Summarise replies, then `loop_replies`.
fn script(summaries: usize, loop_replies: Vec<(u16, String)>) -> Vec<(u16, String)> {
    let mut v = vec![openai("s"); summaries];
    v.extend(loop_replies);
    v
}

fn use_model(fx: &Fx) {
    let t = fs::read_to_string(config_file(fx)).unwrap();
    fs::write(
        config_file(fx),
        t.replace("model = \"m1\"", "model = \"test-model\""),
    )
    .unwrap();
}

fn last_line(out: &std::process::Output) -> String {
    text(out).0.lines().last().unwrap_or("").to_string()
}

fn inbox_json(fx: &Fx) -> serde_json::Value {
    let out = fx.sb.cmd().args(["inbox", "--json"]).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_propose_call_makes_a_proposal_by_the_model() {
    let fx = fx();
    let stub = StubProvider::start(script(
        SHOP_CHUNKS,
        vec![
            openai_call("propose", brief_args("projects/shop/BRIEF.md")),
            openai("Anything else?"),
        ],
    ));
    llm(&fx, "openai", &stub.url(), "");
    use_model(&fx);
    let out = interview(&fx).write_stdin("/done\n").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let list = inbox_json(&fx);
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list[0]["proposed_by"], "onboard:test-model");
    assert_eq!(last_line(&out), "proposals made: 1; run fbrain review");
}

#[test]
fn the_owner_answer_reaches_the_model() {
    let fx = fx();
    let stub = StubProvider::start(script(
        SHOP_CHUNKS,
        vec![openai("What does shop sell?"), openai("Thanks")],
    ));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("Tea\n/done\n").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let reqs = stub.requests();
    let msgs = reqs[SHOP_CHUNKS + 1].body["messages"].as_array().unwrap();
    let last = msgs.last().unwrap();
    assert_eq!(last["role"], "user");
    assert!(last["content"].as_str().unwrap().contains("Tea"), "{last}");
}

#[test]
fn a_failed_tool_call_is_returned_to_the_model() {
    let fx = fx();
    let stub = StubProvider::start(script(
        SHOP_CHUNKS,
        vec![openai_call("propose", brief_args("../x")), openai("Ok")],
    ));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("/done\n").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let reqs = stub.requests();
    let msgs = reqs[SHOP_CHUNKS + 1].body["messages"].as_array().unwrap();
    let tool = msgs.iter().find(|m| m["role"] == "tool").unwrap();
    assert!(
        tool["content"].as_str().unwrap().starts_with("error: "),
        "{tool}"
    );
    assert_eq!(last_line(&out), "proposals made: 0; run fbrain review");
}

#[test]
fn anthropic_tool_use_is_parsed() {
    let fx = fx();
    let mut replies = vec![anthropic("s"); SHOP_CHUNKS];
    replies.push(anthropic_call(
        "propose",
        brief_args("projects/shop/BRIEF.md"),
    ));
    replies.push(anthropic("Anything else?"));
    let stub = StubProvider::start(replies);
    llm(
        &fx,
        "anthropic",
        &stub.url(),
        &format!("api_key = \"{}\"", key("c")),
    );
    use_model(&fx);
    let out = interview(&fx).write_stdin("/done\n").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    assert_eq!(inbox_json(&fx).as_array().unwrap().len(), 1);
    let reqs = stub.requests();
    let last = reqs.last().unwrap();
    assert!(last.body["tools"][0]["input_schema"].is_object());
    let tail = last.body["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .to_string();
    assert!(tail.contains("tool_result"), "{tail}");
}

#[test]
fn eof_ends_like_done() {
    let fx = fx();
    let stub = StubProvider::start(script(SHOP_CHUNKS, vec![openai("Question?")]));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    assert_eq!(last_line(&out), "proposals made: 0; run fbrain review");
}

#[test]
fn an_onboarded_brief_maps_the_repo() {
    let fx = fx();
    let stub = StubProvider::start(script(
        SHOP_CHUNKS,
        vec![
            openai_call("propose", brief_args("projects/shop/BRIEF.md")),
            openai("Done"),
        ],
    ));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("/done\n").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let id = inbox_json(&fx)[0]["id"].as_str().unwrap().to_string();
    commit_all(&fx.brain, "proposals");
    fx.sb
        .cmd()
        .args(["review", &id, "--approve", "--yes-i-am-faisal"])
        .assert()
        .success();
    let cfg: toml::Table = fs::read_to_string(fx.brain.join(".fbrain.toml"))
        .unwrap()
        .parse()
        .unwrap();
    let repo = cfg["projects"]["shop"]["repos"][0].as_str().unwrap();
    assert_eq!(
        repo,
        fx.repo
            .canonicalize()
            .unwrap()
            .display()
            .to_string()
            .trim_start_matches(r"\\?\")
    );
}

#[test]
fn model_escape_sequences_are_not_printed_raw() {
    let fx = fx();
    let stub = StubProvider::start(script(SHOP_CHUNKS, vec![openai("hi \u{1b}[2Jthere")]));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    assert!(text(&out).0.contains("there"));
    assert!(!out.stdout.contains(&0x1b));
}

#[test]
fn a_private_note_is_not_in_the_system_prompt() {
    let fx = fx();
    write(
        &fx.brain,
        "projects/shop/decisions/Decision - Salary.md",
        "---\nprivate: true\n---\n# Salary\n\nsecret pay\n",
    );
    commit_all(&fx.brain, "private note");
    let stub = StubProvider::start(script(SHOP_CHUNKS, vec![openai("Question?")]));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    assert!(stub.requests().len() > SHOP_CHUNKS);
    assert!(!bodies(&stub)
        .iter()
        .any(|b| b.contains("Decision - Salary")));
}

/// A brain with an expired note in `projects/shop/status.md` and a mapped shop repo.
fn review_fx() -> Fx {
    let sb = Sandbox::new();
    let r = sb.root.join("shop");
    write(&r, "a.txt", "a");
    common::git(&r, &["init", "-q"]);
    commit_all(&r, "old work");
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
    write(
        &b,
        "projects/shop/status.md",
        "---\nvalid_to: 2020-01-01\n---\n# Status\n\nOld status.\n",
    );
    common::git(&b, &["init", "-q"]);
    commit_all(&b, "notes");
    Fx {
        sb,
        brain: b,
        repo: r,
    }
}

fn review(fx: &Fx) -> assert_cmd::Command {
    let mut c = fx.sb.cmd();
    c.arg("--brain")
        .arg(&fx.brain)
        .args(["interview", "--review"]);
    c
}

#[test]
fn review_routes_to_the_review_scope() {
    let fx = review_fx();
    let stub = StubProvider::start(many(openai("Question?")));
    llm(&fx, "openai", &stub.url(), "");
    let out = review(&fx).write_stdin("").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let reqs = stub.requests();
    let first = reqs
        .iter()
        .find(|r| r.body["messages"][1]["content"] == "Start.")
        .expect("a loop request");
    let system = first.body["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("projects/shop/status.md"), "{system}");
}

#[test]
fn a_scope_stops_after_200_model_turns() {
    let fx = fx();
    let calls = vec![openai_call("get", json!({"note": "nope"})); 200];
    let stub = StubProvider::start(script(SHOP_CHUNKS, calls));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx)
        .write_stdin("\n".repeat(20))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    assert!(text(&out).1.contains("stopped after 200 model turns"));
    assert_eq!(stub.requests().len(), SHOP_CHUNKS + 200);
    assert_eq!(last_line(&out), "proposals made: 0; run fbrain review");
}

// Fix round 1: protocol grouping, owner control, brain notes consent, whole-run stop, repo map.

fn openai_calls(names_args: Vec<(&str, serde_json::Value)>) -> (u16, String) {
    let calls: Vec<_> = names_args
        .into_iter()
        .enumerate()
        .map(|(i, (n, a))| {
            json!({"id": format!("call_{i}"), "type": "function",
                   "function": {"name": n, "arguments": a.to_string()}})
        })
        .collect();
    (
        200,
        json!({"choices": [{"message": {"role": "assistant", "content": null,
                                         "tool_calls": calls}}]})
        .to_string(),
    )
}

fn loop_requests(stub: &StubProvider) -> Vec<common::StubRequest> {
    stub.requests()
        .into_iter()
        .filter(|r| r.body.get("tools").is_some())
        .collect()
}

#[test]
fn anthropic_results_of_one_reply_share_one_user_message() {
    let fx = fx();
    let two = (
        200,
        json!({"content": [
            {"type": "tool_use", "id": "tu_a", "name": "get", "input": {"note": "x"}},
            {"type": "tool_use", "id": "tu_b", "name": "get", "input": {"note": "y"}}]})
        .to_string(),
    );
    let mut replies = vec![anthropic("s"); SHOP_CHUNKS];
    replies.push(two);
    replies.push(anthropic("Done"));
    let stub = StubProvider::start(replies);
    llm(
        &fx,
        "anthropic",
        &stub.url(),
        &format!("api_key = \"{}\"", key("c")),
    );
    let out = interview(&fx).write_stdin("/done\n").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let reqs = stub.requests();
    let msgs = reqs.last().unwrap().body["messages"]
        .as_array()
        .unwrap()
        .clone();
    let last = msgs.last().unwrap();
    assert_eq!(last["role"], "user");
    let ids: Vec<_> = last["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            (
                b["type"].as_str().unwrap(),
                b["tool_use_id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(ids, vec![("tool_result", "tu_a"), ("tool_result", "tu_b")]);
    assert_eq!(msgs[msgs.len() - 2]["role"], "assistant");
}

#[test]
fn ten_tool_only_turns_ask_the_owner_and_done_stops() {
    let fx = fx();
    let calls = vec![openai_call("get", json!({"note": "nope"})); 15];
    let stub = StubProvider::start(script(SHOP_CHUNKS, calls));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("/done\n").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    assert!(
        text(&out).1.contains(
            "the model has made 10 tool calls without a question. Enter to continue, /next to move on, /done to stop:"
        ),
        "{}",
        text(&out).1
    );
    assert_eq!(loop_requests(&stub).len(), 10);
    assert_eq!(last_line(&out), "proposals made: 0; run fbrain review");
}

#[test]
fn the_21st_call_of_one_reply_gets_an_error_result() {
    let fx = fx();
    let calls: Vec<_> = (0..21).map(|_| ("get", json!({"note": "nope"}))).collect();
    let stub = StubProvider::start(script(
        SHOP_CHUNKS,
        vec![openai_calls(calls), openai("Done")],
    ));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("/done\n").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let reqs = stub.requests();
    let msgs = reqs.last().unwrap().body["messages"]
        .as_array()
        .unwrap()
        .clone();
    let results: Vec<_> = msgs.iter().filter(|m| m["role"] == "tool").collect();
    assert_eq!(results.len(), 21);
    assert_eq!(
        results[20]["content"],
        "error: too many tool calls in one reply"
    );
    assert_ne!(
        results[19]["content"],
        "error: too many tool calls in one reply"
    );
}

fn brain_note(fx: &Fx) {
    write(
        &fx.brain,
        "projects/shop/decisions/Decision - Tea.md",
        "# Tea\n\nWe sell oolong.\n",
    );
    commit_all(&fx.brain, "note");
}

fn remote_fx(replies: Vec<(u16, String)>) -> (Fx, StubProvider) {
    let fx = fx();
    brain_note(&fx);
    let stub = StubProvider::start(replies);
    llm(
        &fx,
        "openai",
        &stub.url(),
        &format!("api_key = \"{}\"", key("b")),
    );
    (fx, stub)
}

fn tool_names(r: &common::StubRequest) -> Vec<String> {
    r.body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_remote_run_without_brain_notes_offers_no_search_or_get() {
    let (fx, stub) = remote_fx(script(SHOP_CHUNKS, vec![openai("Question?")]));
    let out = interview(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin("\n")
        .output()
        .unwrap();
    let (_, err) = text(&out);
    assert!(out.status.success(), "{err}");
    assert!(
        err.lines().any(|l| l.contains("[ ]")
            && l.contains("brain:notes")
            && l.contains("your non-private brain notes, through search and get")),
        "{err}"
    );
    let first = loop_requests(&stub).remove(0);
    assert_eq!(tool_names(&first), vec!["propose"]);
    assert!(!first.body.to_string().contains("Decision - Tea"));
}

#[test]
fn ticking_brain_notes_offers_search_get_and_the_notes() {
    let (fx, stub) = remote_fx(script(SHOP_CHUNKS, vec![openai("Question?")]));
    let probe = interview(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin("q\n")
        .output()
        .unwrap();
    let n = text(&probe)
        .1
        .lines()
        .find(|l| l.contains("brain:notes"))
        .and_then(|l| l.trim().split('.').next().map(str::to_string))
        .expect("a brain:notes line");
    let out = interview(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin(format!("{n}\n\n"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let first = loop_requests(&stub).remove(0);
    let names = tool_names(&first);
    assert!(
        names.contains(&"search".into()) && names.contains(&"get".into()),
        "{names:?}"
    );
    assert!(first.body.to_string().contains("Decision - Tea"));
}

#[test]
fn done_in_the_first_scope_ends_the_whole_onboard_run() {
    let fx = fx();
    let other = fx.sb.root.join("kiosk");
    write(&other, "README.md", "Kiosk prints tickets.\n");
    common::git(&other, &["init", "-q"]);
    commit_all(&other, "add readme");
    let stub = StubProvider::start(many(openai("Question?")));
    llm(&fx, "openai", &stub.url(), "");
    let out = fx
        .sb
        .cmd()
        .arg("onboard")
        .arg("--repo")
        .arg(&fx.repo)
        .arg("--repo")
        .arg(&other)
        .write_stdin("/done\n")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    assert_eq!(loop_requests(&stub).len(), 1);
    assert_eq!(last_line(&out), "proposals made: 0; run fbrain review");
}

#[test]
fn a_repo_mapped_to_another_project_is_refused() {
    let fx = fx();
    let canon = fx.repo.canonicalize().unwrap().display().to_string();
    let cfg = fx.brain.join(".fbrain.toml");
    let mut t = fs::read_to_string(&cfg).unwrap();
    t.push_str(&format!("\n[projects.other]\nrepos = ['{canon}']\n"));
    fs::write(&cfg, t).unwrap();
    commit_all(&fx.brain, "map");
    let stub = StubProvider::start(many(openai("s")));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("").output().unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains(&format!("repo {canon} is already mapped to project other")),
        "{err}"
    );
    assert!(stub.requests().is_empty());
}

#[test]
fn a_remote_review_without_brain_notes_stops_before_any_request() {
    let fx = review_fx();
    let stub = StubProvider::start(many(openai("Question?")));
    llm(
        &fx,
        "openai",
        &stub.url(),
        &format!("api_key = \"{}\"", key("b")),
    );
    let out = review(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin("\n")
        .output()
        .unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains(
            "review reads your notes; tick brain:notes to send them, or use a local endpoint"
        ),
        "{err}"
    );
    assert!(stub.requests().is_empty());
}

#[test]
fn a_remote_review_with_brain_notes_ticked_proceeds() {
    let fx = review_fx();
    let stub = StubProvider::start(many(openai("Question?")));
    llm(
        &fx,
        "openai",
        &stub.url(),
        &format!("api_key = \"{}\"", key("b")),
    );
    let probe = review(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin("q\n")
        .output()
        .unwrap();
    let n = text(&probe)
        .1
        .lines()
        .find(|l| l.contains("brain:notes"))
        .and_then(|l| l.trim().split('.').next().map(str::to_string))
        .expect("a brain:notes line");
    let out = review(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin(format!("{n}\n\n"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    assert!(!loop_requests(&stub).is_empty());
}

// Final fix wave.

fn kiosk(fx: &Fx) -> PathBuf {
    let other = fx.sb.root.join("kiosk");
    write(&other, "README.md", "Kiosk prints tickets.\n");
    common::git(&other, &["init", "-q"]);
    commit_all(&other, "add readme");
    other
}

fn onboard(fx: &Fx, repos: &[&PathBuf]) -> assert_cmd::Command {
    let mut c = fx.sb.cmd();
    c.arg("onboard");
    for r in repos {
        c.arg("--repo").arg(r);
    }
    c
}

/// Chunks the Me scope summarises for the repos `shop` and `kiosk`: docs and git of each.
const ME_CHUNKS: usize = 4;

#[test]
fn next_ends_a_scope_and_done_ends_the_run() {
    let fx = fx();
    let other = kiosk(&fx);
    let mut replies = vec![openai("s"); ME_CHUNKS];
    replies.extend([
        openai("Me question?"),
        openai("Shop question?"),
        openai_call("propose", brief_args("projects/kiosk/BRIEF.md")),
        openai("Kiosk question?"),
    ]);
    let stub = StubProvider::start(replies);
    llm(&fx, "openai", &stub.url(), "");
    let out = onboard(&fx, &[&fx.repo, &other])
        .write_stdin("/next\n/next\n/done\n")
        .output()
        .unwrap();
    let (_, err) = text(&out);
    assert!(out.status.success(), "{err}");
    assert_eq!(loop_requests(&stub).len(), 4, "{err}");
    assert!(err.contains("next: project shop"), "{err}");
    assert!(err.contains("next: project kiosk"), "{err}");
    assert_eq!(
        err.matches("(type /next to move on, /done to finish)")
            .count(),
        1,
        "{err}"
    );
    let list = inbox_json(&fx);
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert!(
        list[0].to_string().contains("projects/kiosk/BRIEF.md"),
        "{list}"
    );
    assert_eq!(last_line(&out), "proposals made: 1; run fbrain review");
}

#[test]
fn next_at_the_checkpoint_moves_to_the_next_scope() {
    let fx = fx();
    let mut replies = vec![openai("s"); 2];
    replies.extend(vec![openai_call("get", json!({"note": "nope"})); 10]);
    replies.push(openai("Shop question?"));
    let stub = StubProvider::start(replies);
    llm(&fx, "openai", &stub.url(), "");
    let out = onboard(&fx, &[&fx.repo])
        .write_stdin("/next\n/next\n")
        .output()
        .unwrap();
    let (_, err) = text(&out);
    assert!(out.status.success(), "{err}");
    assert!(err.contains("next: project shop"), "{err}");
    assert_eq!(loop_requests(&stub).len(), 11, "{err}");
}

#[test]
fn a_stop_in_a_later_scope_says_nothing_more_was_sent_and_keeps_the_count() {
    let fx = fx();
    let stub = StubProvider::start(script(2, vec![openai("Me question?")]));
    llm(
        &fx,
        "openai",
        &stub.url(),
        &format!("api_key = \"{}\"", key("b")),
    );
    let out = onboard(&fx, &[&fx.repo])
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin("\n/next\nq\n")
        .output()
        .unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("stopped; nothing more was sent"), "{err}");
    assert_eq!(last_line(&out), "proposals made: 0; run fbrain review");
}

#[test]
fn a_mapped_repo_is_refused_before_the_me_scope_sends_anything() {
    let fx = fx();
    let canon = fx.repo.canonicalize().unwrap().display().to_string();
    let cfg = fx.brain.join(".fbrain.toml");
    let mut t = fs::read_to_string(&cfg).unwrap();
    t.push_str(&format!("\n[projects.other]\nrepos = ['{canon}']\n"));
    fs::write(&cfg, t).unwrap();
    commit_all(&fx.brain, "map");
    let stub = StubProvider::start(many(openai("s")));
    llm(&fx, "openai", &stub.url(), "");
    let out = onboard(&fx, &[&fx.repo]).write_stdin("").output().unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("is already mapped to project other"), "{err}");
    assert!(stub.requests().is_empty());
    assert_eq!(last_line(&out), "proposals made: 0; run fbrain review");
}

#[test]
fn an_empty_map_reply_is_retried_once() {
    let fx = fx();
    let stub = StubProvider::start(vec![
        openai("s"),
        openai(""),
        openai("s2"),
        openai("Question?"),
    ]);
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("/done\n").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    assert_eq!(stub.requests().len(), 4);
    // The summarise instructions name no MCP tool: the built-in path has none.
    let system = stub.requests()[0].body["messages"][0]["content"].to_string();
    assert!(!system.contains("onboard_summary"), "{system}");
}

#[test]
fn two_empty_map_replies_stop_with_the_cache_count() {
    let fx = fx();
    let stub = StubProvider::start(vec![openai("s"), openai(""), openai("")]);
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("/done\n").output().unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains(&format!(
            "{} sent no text for git:shop twice; 1 of 2 chunks are cached, rerun to continue",
            stub.url()
        )),
        "{err}"
    );
    assert_eq!(stub.requests().len(), 3);
}

#[test]
fn an_error_body_that_echoes_the_key_is_scrubbed() {
    let fx = fx();
    // A known prefix with a dot in it: `redact` alone would cut the key short.
    let k = format!("{}{}.{}", "sk-", "a".repeat(20), "tail12345");
    let stub = StubProvider::start(vec![(401, format!("bad key {k} given"))]);
    llm(&fx, "openai", &stub.url(), &format!("api_key = \"{k}\""));
    let out = interview(&fx).write_stdin("").output().unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("answered 401"), "{err}");
    assert!(!err.contains("tail12345") && !err.contains(&k), "{err}");
    assert!(err.contains("[redacted]"), "{err}");
}

#[test]
fn a_base_url_path_is_not_echoed_in_the_missing_key_error() {
    let fx = fx();
    llm(&fx, "openai", "https://api.example.com/v1/deep", "");
    let out = interview(&fx).write_stdin("").output().unwrap();
    let (_, err) = text(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains("no API key for https://api.example.com:"),
        "{err}"
    );
}

#[test]
fn an_empty_assistant_turn_is_not_sent_back() {
    let fx = fx();
    let empty = (200, json!({"content": []}).to_string());
    let mut replies = vec![anthropic("s"); SHOP_CHUNKS];
    replies.extend([empty, anthropic("Question?")]);
    let stub = StubProvider::start(replies);
    llm(
        &fx,
        "anthropic",
        &stub.url(),
        &format!("api_key = \"{}\"", key("c")),
    );
    let out = interview(&fx).write_stdin("go\n/done\n").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let last = stub.requests().last().unwrap().body["messages"]
        .as_array()
        .unwrap()
        .clone();
    assert!(last.iter().all(|m| m["role"] != "assistant"), "{last:?}");
    assert_eq!(text(&out).0.lines().filter(|l| l.is_empty()).count(), 0);
}

#[test]
fn a_summary_budget_triggers_one_reduce_completion() {
    let fx = fx();
    let big = "x".repeat(100);
    let stub = StubProvider::start(vec![
        openai(&big),
        openai(&big),
        openai("short"),
        openai("Question?"),
    ]);
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx)
        .env("FBRAIN_TEST_REDUCE_CHARS", "150")
        .write_stdin("/done\n")
        .output()
        .unwrap();
    let (_, err) = text(&out);
    assert!(out.status.success(), "{err}");
    let reqs = stub.requests();
    assert_eq!(reqs.len(), 4, "{err}");
    assert!(reqs[2].body.get("tools").is_none());
    let user = reqs[2].body["messages"][1]["content"].as_str().unwrap();
    assert_eq!(user.matches(&big).count(), 2, "{user}");
    let system = reqs[3].body["messages"][0]["content"].as_str().unwrap();
    assert!(
        system.contains("short") && !system.contains(&big),
        "{system}"
    );
    assert!(err.contains("k tokens of context per turn"), "{err}");
}

#[test]
fn a_local_endpoint_also_prints_the_context_size() {
    let fx = fx();
    let stub = StubProvider::start(script(SHOP_CHUNKS, vec![openai("Question?")]));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("/done\n").output().unwrap();
    assert!(
        text(&out).1.contains("k tokens of context per turn"),
        "{}",
        text(&out).1
    );
}

#[test]
fn a_long_model_name_is_cut_in_proposed_by() {
    let fx = fx();
    let stub = StubProvider::start(script(
        SHOP_CHUNKS,
        vec![
            openai_call("propose", brief_args("projects/shop/BRIEF.md")),
            openai("Anything else?"),
        ],
    ));
    llm(&fx, "openai", &stub.url(), "");
    let t = fs::read_to_string(config_file(&fx)).unwrap();
    fs::write(
        config_file(&fx),
        t.replace(
            "model = \"m1\"",
            &format!("model = \"{}\"", "m".repeat(100)),
        ),
    )
    .unwrap();
    let out = interview(&fx).write_stdin("/done\n").output().unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let by = inbox_json(&fx)[0]["proposed_by"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(by.chars().count(), 64, "{by}");
    assert!(by.starts_with("onboard:mmm"));
}

#[cfg(unix)]
#[test]
fn an_api_key_next_to_api_key_env_still_warns_about_the_mode() {
    use std::os::unix::fs::PermissionsExt;
    let fx = fx();
    let stub = StubProvider::start(many(openai("s")));
    llm(
        &fx,
        "openai",
        &stub.url(),
        &format!("api_key_env = \"FB_KEY\"\napi_key = \"{}\"", key("e")),
    );
    let cfg = config_file(&fx);
    fs::set_permissions(&cfg, fs::Permissions::from_mode(0o644)).unwrap();
    let out = interview(&fx)
        .env("FB_KEY", key("f"))
        .write_stdin("")
        .output()
        .unwrap();
    assert!(
        text(&out)
            .1
            .contains("holds an API key and other users can read it"),
        "{}",
        text(&out).1
    );
}

#[test]
fn a_model_that_calls_get_with_brain_notes_unticked_gets_an_error() {
    let (fx, stub) = remote_fx(script(
        SHOP_CHUNKS,
        vec![
            openai_calls(vec![
                (
                    "get",
                    json!({"note": "projects/shop/decisions/Decision - Tea.md"}),
                ),
                ("search", json!({"query": "oolong"})),
            ]),
            openai("Question?"),
        ],
    ));
    let out = interview(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin("\n/done\n")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out).1);
    let msgs = stub.requests().last().unwrap().body["messages"]
        .as_array()
        .unwrap()
        .clone();
    let results: Vec<_> = msgs.iter().filter(|m| m["role"] == "tool").collect();
    assert_eq!(results.len(), 2);
    for r in results {
        assert!(r["content"].as_str().unwrap().starts_with("error: "), "{r}");
        assert!(!r["content"].to_string().contains("oolong"), "{r}");
    }
}

fn propose_calls(range: std::ops::Range<usize>) -> (u16, String) {
    openai_calls(
        range
            .map(|i| {
                (
                    "propose",
                    brief_args(&format!("projects/shop/decisions/Decision - N{i:02}.md")),
                )
            })
            .collect(),
    )
}

#[test]
fn a_scope_stops_after_300_tool_calls() {
    let fx = fx();
    let calls: Vec<_> = (0..20).map(|_| ("get", json!({"note": "nope"}))).collect();
    let stub = StubProvider::start(script(SHOP_CHUNKS, vec![openai_calls(calls); 16]));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("\n".repeat(5)).output().unwrap();
    let (_, err) = text(&out);
    assert!(out.status.success(), "{err}");
    assert!(
        err.contains("stopped after 300 tool calls in one scope"),
        "{err}"
    );
    assert_eq!(loop_requests(&stub).len(), 16);
    assert_eq!(last_line(&out), "proposals made: 0; run fbrain review");
}

#[test]
fn a_run_stops_after_50_proposals() {
    let fx = fx();
    let stub = StubProvider::start(script(
        SHOP_CHUNKS,
        vec![
            propose_calls(0..20),
            propose_calls(20..40),
            propose_calls(40..60),
        ],
    ));
    llm(&fx, "openai", &stub.url(), "");
    let out = interview(&fx).write_stdin("\n").output().unwrap();
    let (_, err) = text(&out);
    assert!(out.status.success(), "{err}");
    assert!(
        err.contains("stopped after 50 proposals in one run"),
        "{err}"
    );
    assert_eq!(loop_requests(&stub).len(), 3);
    assert_eq!(last_line(&out), "proposals made: 50; run fbrain review");
}

#[cfg(unix)]
#[test]
fn a_consent_label_is_printed_without_escape_sequences() {
    let fx = fx();
    let bin = fx.sb.root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    // `auth status` works; the PR list fails with an escape sequence on its first stderr line.
    common::write_gh_stub(
        &bin,
        "if [ \"$1\" = auth ]; then exit 0; fi\nprintf '\\033[31mred\\n' >&2\nexit 1",
    );
    let stub = StubProvider::start(many(openai("s")));
    llm(
        &fx,
        "openai",
        &stub.url(),
        &format!("api_key = \"{}\"", key("b")),
    );
    let out = interview(&fx)
        .env("FBRAIN_TEST_TREAT_AS_REMOTE", "1")
        .write_stdin("q\n")
        .output()
        .unwrap();
    let (_, err) = text(&out);
    assert!(err.contains("github:shop"), "{err}");
    assert!(!err.contains('\u{1b}'), "{err:?}");
}
