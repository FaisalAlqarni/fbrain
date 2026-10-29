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
        o.trim_end().ends_with(&format!("summaries ready: {n}")),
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
    assert_eq!(stub.requests().len(), first);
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
        err.contains(&format!("no API key for {}", stub.url())),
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
        .write_stdin("")
        .output()
        .unwrap();
    let (o, err) = text(&out);
    assert!(out.status.success(), "{err}");
    // A chunk the Me pass cached is not requested again for its project, so requests <= summaries.
    let ready: usize = o
        .trim_end()
        .rsplit("summaries ready: ")
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("no summaries line in {o}"));
    assert!(
        !stub.requests().is_empty() && stub.requests().len() <= ready,
        "{o}"
    );
    for needle in ["Shop sells tea.", "Kiosk prints tickets."] {
        assert!(bodies(&stub).iter().any(|b| b.contains(needle)), "{needle}");
    }
}

#[test]
fn a_base_url_that_is_not_http_is_refused() {
    for url in [
        "localhost:11434/v1",
        "ftp://localhost",
        "http://u:p@localhost",
        "http://localhost/?k=v",
    ] {
        let fx = fx();
        llm(&fx, "openai", url, "api_key = \"k\"");
        let out = interview(&fx).write_stdin("").output().unwrap();
        let (_, err) = text(&out);
        assert_eq!(out.status.code(), Some(1), "{url}: {err}");
        assert!(
            err.contains(&format!("base_url {url} is not a valid http or https URL")),
            "{url}: {err}"
        );
    }
}

#[test]
fn plain_http_to_a_remote_host_is_refused() {
    let fx = fx();
    llm(&fx, "openai", "http://api.example.com", "api_key = \"k\"");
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
