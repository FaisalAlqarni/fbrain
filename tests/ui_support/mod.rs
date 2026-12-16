//! What the `fbrain ui` integration tests share: start the real binary on a temporary brain, talk
//! to it over raw HTTP with exactly the headers given, and check a page for inline code.
#![allow(dead_code)]

use crate::common::{commit_all, git, Sandbox};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::Duration;

pub struct Ui {
    child: Child,
    pub port: u16,
    pub brain: PathBuf,
    pub sb: Sandbox,
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Resp {
    pub status: u16,
    pub headers: std::collections::HashMap<String, String>,
    pub body: String,
}

/// A note file name that is hostile as HTML. `<` and `>` are not allowed in Windows file names,
/// so there the name carries `&` instead, which the page must escape as well.
pub const HOSTILE_NAME: &str = if cfg!(windows) {
    "a&img-src=x.md"
} else {
    "a<img-src=x>.md"
};

/// `HOSTILE_NAME` as it must appear in a page.
pub const HOSTILE_NAME_ESCAPED: &str = if cfg!(windows) {
    "a&amp;img-src=x.md"
} else {
    "a&lt;img-src=x&gt;.md"
};

pub fn write(brain: &Path, rel: &str, text: &str) {
    let p = brain.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

pub fn read(brain: &Path, rel: &str) -> String {
    fs::read_to_string(brain.join(rel)).unwrap()
}

pub fn git_out(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// A committed git brain with `config` after its name, and the `notes` given as `(path, text)`.
pub fn brain_with(sb: &Sandbox, config: &str, notes: &[(&str, &str)]) -> PathBuf {
    let b = sb.root.join("brain");
    fs::create_dir_all(&b).unwrap();
    write(&b, ".fbrain.toml", &format!("name = \"uimore\"\n{config}"));
    for (rel, text) in notes {
        write(&b, rel, text);
    }
    git(&b, &["init", "-q"]);
    commit_all(&b, "init");
    b
}

pub fn start_with(sb: Sandbox, brain: PathBuf) -> Ui {
    let mut child = sb
        .std_cmd()
        .arg("--brain")
        .arg(&brain)
        .args(["ui", "--no-open", "--port", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let url = loop {
        let line = lines
            .next()
            .expect("fbrain ui exited before printing its address")
            .unwrap();
        if let Some(u) = line.strip_prefix("fbrain ui: ") {
            break u.to_string();
        }
    };
    std::mem::forget(lines);
    let port = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|r| r.strip_suffix('/'))
        .unwrap_or_else(|| panic!("unexpected address {url}"));
    Ui {
        port: port.parse().unwrap(),
        child,
        brain,
        sb,
    }
}

pub fn raw(ui: &Ui, method: &str, path: &str, headers: &[(&str, String)], body: &[u8]) -> Resp {
    let mut s = TcpStream::connect(("127.0.0.1", ui.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    let _ = s.write_all(req.as_bytes());
    let _ = s.write_all(body);
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("no HTTP response to {method} {path}: {text:?}"));
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    Resp {
        status,
        headers,
        body: body.to_string(),
    }
}

pub fn host(ui: &Ui) -> (&'static str, String) {
    ("Host", format!("127.0.0.1:{}", ui.port))
}

pub fn origin(ui: &Ui) -> (&'static str, String) {
    ("Origin", format!("http://127.0.0.1:{}", ui.port))
}

pub fn get(ui: &Ui, path: &str) -> Resp {
    raw(ui, "GET", path, &[host(ui)], b"")
}

pub fn pct(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

pub fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", pct(k), pct(v)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn post(ui: &Ui, path: &str, pairs: &[(&str, &str)]) -> Resp {
    post_from(ui, path, pairs, Some(origin(ui)))
}

pub fn post_from(
    ui: &Ui,
    path: &str,
    pairs: &[(&str, &str)],
    from: Option<(&str, String)>,
) -> Resp {
    let mut h = vec![
        host(ui),
        ("Content-Type", "application/x-www-form-urlencoded".into()),
    ];
    h.extend(from);
    raw(ui, "POST", path, &h, form(pairs).as_bytes())
}

pub fn location(r: &Resp) -> String {
    assert_eq!(r.status, 303, "{}", r.body);
    r.headers["location"].clone()
}

/// No script without a `src`, no `<style>`, no `style=` and no `on...=` handler.
pub fn assert_no_inline_code(body: &str, what: &str) {
    let lower = body.to_ascii_lowercase();
    assert!(!lower.contains("<style"), "{what}: <style>");
    assert!(!lower.contains("style="), "{what}: style=");
    let mut rest = lower.as_str();
    while let Some(i) = rest.find("<script") {
        let tag_end = rest[i..].find('>').expect("unclosed <script") + i;
        assert!(
            rest[i..tag_end].contains(" src=\""),
            "{what}: inline <script>"
        );
        rest = &rest[tag_end..];
    }
    for (i, _) in lower.match_indices(" on") {
        let name: String = lower[i + 1..]
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect();
        assert!(
            !(name.len() > 2 && lower[i + 1 + name.len()..].starts_with('=')),
            "{what}: {name}= handler"
        );
    }
}

/// A page that must show hostile text only as text.
pub fn assert_inert(body: &str, what: &str) {
    assert_no_inline_code(body, what);
    for raw in [
        "<script>alert",
        "<img/src=x",
        "\"><img/",
        "<b>boom",
        "<iframe",
        "<svg onload",
    ] {
        assert!(!body.contains(raw), "{what}: raw {raw:?} in the page");
    }
}

/// The fbrain binary in the brain's sandbox, for setting a fixture up through the real CLI.
pub fn cli(ui: &Ui) -> assert_cmd::Command {
    let mut c = ui.sb.cmd();
    c.arg("--brain").arg(&ui.brain);
    c
}
