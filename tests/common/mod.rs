//! The only way tests build a `Command` for the binary. Every later task uses it.
#![allow(dead_code)]

use assert_cmd::Command;
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Command as Std;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;
use tempfile::TempDir;

pub struct Sandbox {
    _tmp: TempDir,
    pub root: PathBuf,
}

impl Sandbox {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        // Plain `C:\...` on Windows, as a user would type it: canonicalize adds `\\?\`, which
        // tools such as node do not accept.
        let root = tmp.path().canonicalize().unwrap();
        let root = match root.to_str().and_then(|r| r.strip_prefix(r"\\?\")) {
            Some(plain) if cfg!(windows) => PathBuf::from(plain),
            _ => root,
        };
        for d in [
            "config",
            "cache",
            "home",
            "appdata",
            "localappdata",
            "xdg-config",
            "xdg-cache",
            "claude",
            "codex",
            "bin",
        ] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        for tool in ["claude", "codex", "opencode"] {
            write_stub(&root.join("bin"), tool);
        }
        write_gh_stub(&root.join("bin"), "exit 1");
        Sandbox { _tmp: tmp, root }
    }

    pub fn config_dir(&self) -> PathBuf {
        self.root.join("config")
    }

    /// The stub standing in for `tool` (`claude`, `codex`, `opencode`) on PATH.
    pub fn stub(&self, tool: &str) -> PathBuf {
        let name = if cfg!(windows) {
            format!("{tool}.cmd")
        } else {
            tool.to_string()
        };
        self.root.join("bin").join(name)
    }

    pub fn stub_log(&self) -> PathBuf {
        self.root.join("stub.log")
    }

    /// A command for the `fbrain` binary with every user-level location redirected into the sandbox.
    pub fn cmd(&self) -> Command {
        Command::from_std(self.std_cmd())
    }

    /// The same sandbox as a `std::process::Command`, for tests that spawn and keep a process.
    pub fn std_cmd(&self) -> std::process::Command {
        self.sandboxed(std::process::Command::new(fbrain_exe()))
    }

    /// The same sandbox for another copy of the binary (an install that is later deleted).
    pub fn std_cmd_for(&self, exe: &Path) -> std::process::Command {
        self.sandboxed(std::process::Command::new(exe))
    }

    /// `sh -c <line>` in the same sandbox: runs a hook command string the way a harness does.
    #[cfg(unix)]
    pub fn shell_cmd(&self, line: &str) -> std::process::Command {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", line]);
        self.sandboxed(c)
    }

    /// `FBRAIN_RUNTIME_DIR` of this sandbox: the resident process's socket, token and pid file.
    pub fn runtime_dir(&self) -> PathBuf {
        self.root.join("run")
    }

    /// The pid in this sandbox's server pid file, if there is one.
    pub fn server_pid(&self) -> Option<u32> {
        fs::read_to_string(self.runtime_dir().join("serve.pid"))
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    pub fn sandboxed(&self, mut cmd: std::process::Command) -> std::process::Command {
        let r = &self.root;
        let paths = [
            ("FBRAIN_CONFIG_DIR", "config"),
            ("FBRAIN_CACHE_DIR", "cache"),
            ("HOME", "home"),
            ("USERPROFILE", "home"),
            ("APPDATA", "appdata"),
            ("LOCALAPPDATA", "localappdata"),
            ("XDG_CONFIG_HOME", "xdg-config"),
            ("XDG_CACHE_HOME", "xdg-cache"),
            ("CLAUDE_CONFIG_DIR", "claude"),
            ("CODEX_HOME", "codex"),
            ("FBRAIN_RUNTIME_DIR", "run"),
        ];
        for (var, dir) in paths {
            cmd.env(var, r.join(dir));
        }
        let mut dirs = vec![r.join("bin")];
        dirs.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        cmd.env("PATH", std::env::join_paths(dirs).unwrap());
        cmd.env("FBRAIN_STUB_LOG", self.stub_log());
        cmd.env_remove("FBRAIN_BRAIN");
        cmd.env_remove("FBRAIN_HARNESS");
        // Tests run inside agent sessions; the markers those set must not reach the binary.
        for var in ["CLAUDECODE", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_ENV_FILE"] {
            cmd.env_remove(var);
        }
        // No test may reach the network; tests that need a model opt in with env_remove.
        cmd.env("FBRAIN_OFFLINE", "1");
        cmd.env_remove("FBRAIN_MODEL");
        for var in [
            "FBRAIN_SERVE_IDLE_SECS",
            "FBRAIN_TEST_SERVE_DELAY_MS",
            "FBRAIN_TEST_SERVE_FAIL",
            "FBRAIN_TEST_FAKE_VERSION",
            "FBRAIN_TEST_CHUNK_TOKENS",
            "FBRAIN_TEST_TREAT_AS_REMOTE",
            "FBRAIN_TEST_REDUCE_CHARS",
            "FBRAIN_TEST_AUTO_MODEL_TIMEOUT_MS",
        ] {
            cmd.env_remove(var);
        }
        for (k, v) in [
            ("GIT_AUTHOR_NAME", "Test"),
            ("GIT_AUTHOR_EMAIL", "test@example.com"),
            ("GIT_COMMITTER_NAME", "Test"),
            ("GIT_COMMITTER_EMAIL", "test@example.com"),
            ("GIT_CONFIG_COUNT", "2"),
            ("GIT_CONFIG_KEY_0", "commit.gpgsign"),
            ("GIT_CONFIG_VALUE_0", "false"),
            // Git for Windows' default; fbrain must keep notes LF regardless.
            ("GIT_CONFIG_KEY_1", "core.autocrlf"),
            ("GIT_CONFIG_VALUE_1", "true"),
        ] {
            cmd.env(k, v);
        }
        cmd.current_dir(r);
        cmd
    }

    /// Copies `tests/fixtures/brains/<name>` into the sandbox and returns the copy.
    pub fn fixture_brain(&self, name: &str) -> PathBuf {
        // The bench crate includes this module too, so look upward for the fixtures.
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .map(|a| a.join("tests/fixtures/brains").join(name))
            .find(|p| p.exists())
            .expect("fixture brain");
        let dst = self.root.join(format!("fixture-{name}"));
        copy_dir(&src, &dst);
        dst
    }
}

/// Runs a command with a pseudo terminal as its stdin, the way Faisal runs it, and collects the
/// output through pipes. Callers set any agent marker on `cmd` themselves.
#[cfg(unix)]
pub fn owner_output(mut cmd: std::process::Command) -> std::process::Output {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::process::Stdio;
    let (mut m, mut s) = (0, 0);
    let rc = unsafe {
        libc::openpty(
            &mut m,
            &mut s,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(rc, 0);
    let (_master, slave) = unsafe { (OwnedFd::from_raw_fd(m), OwnedFd::from_raw_fd(s)) };
    cmd.stdin(Stdio::from(slave));
    cmd.output().unwrap()
}

/// Stops the resident process this sandbox started, found through its own pid file only.
impl Drop for Sandbox {
    fn drop(&mut self) {
        for pid in sandbox_servers(self) {
            terminate(pid);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while alive(pid) && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            if alive(pid) {
                force_kill(pid);
            }
        }
    }
}

/// Servers of this sandbox. On Linux every live `fbrain serve` whose environment names this
/// sandbox's runtime dir, so a test that changed the pid file still cleans up; elsewhere the
/// pid file's server.
#[cfg(target_os = "linux")]
fn sandbox_servers(sb: &Sandbox) -> Vec<u32> {
    let mut out = Vec::new();
    for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let cmd = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        if cmd.split(|b| *b == 0).any(|a| a == b"serve")
            && is_sandbox_server(pid, &sb.runtime_dir())
            && alive(pid)
        {
            out.push(pid);
        }
    }
    out
}

#[cfg(not(target_os = "linux"))]
fn sandbox_servers(sb: &Sandbox) -> Vec<u32> {
    sb.server_pid()
        .filter(|p| is_sandbox_server(*p, &sb.runtime_dir()))
        .into_iter()
        .collect()
}

/// Whether `pid` is a live (not zombie) process.
#[cfg(target_os = "linux")]
pub fn alive(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| {
        s.rsplit_once(") ")
            .is_some_and(|(_, rest)| !rest.starts_with('Z'))
    })
}

#[cfg(all(unix, not(target_os = "linux")))]
pub fn alive(pid: u32) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            o.status.success() && !s.trim().is_empty() && !s.trim().starts_with('Z')
        })
}

#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
}

/// The pid belongs to a server of this sandbox, not to a process that reused the number.
#[cfg(target_os = "linux")]
fn is_sandbox_server(pid: u32, runtime: &Path) -> bool {
    let want = format!("FBRAIN_RUNTIME_DIR={}", runtime.display());
    fs::read(format!("/proc/{pid}/environ"))
        .is_ok_and(|e| e.split(|b| *b == 0).any(|kv| kv == want.as_bytes()))
}

#[cfg(all(unix, not(target_os = "linux")))]
fn is_sandbox_server(pid: u32, _runtime: &Path) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            s.contains("fbrain") && s.contains("serve")
        })
}

#[cfg(windows)]
fn is_sandbox_server(pid: u32, _runtime: &Path) -> bool {
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("fbrain"))
}

#[cfg(unix)]
fn terminate(pid: u32) {
    let _ = std::process::Command::new("kill")
        .arg(pid.to_string())
        .status();
}

#[cfg(unix)]
fn force_kill(pid: u32) {
    let _ = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status();
}

#[cfg(windows)]
fn terminate(pid: u32) {
    force_kill(pid)
}

#[cfg(windows)]
fn force_kill(pid: u32) {
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .output();
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &to);
        } else {
            fs::copy(e.path(), to).unwrap();
        }
    }
}

#[cfg(unix)]
fn write_stub(bin: &Path, tool: &str) {
    use std::os::unix::fs::PermissionsExt;
    let p = bin.join(tool);
    fs::write(
        &p,
        format!("#!/bin/sh\necho \"{tool} $@\" >> \"$FBRAIN_STUB_LOG\"\n"),
    )
    .unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(windows)]
fn write_stub(bin: &Path, tool: &str) {
    fs::write(
        bin.join(format!("{tool}.cmd")),
        // Redirect first: `echo x %* >> f` would log a trailing space.
        format!("@echo off\r\n>> \"%FBRAIN_STUB_LOG%\" echo {tool} %*\r\n"),
    )
    .unwrap();
}

/// A `gh` on PATH that runs `body` (shell on unix, batch on Windows). The default fails every call.
#[cfg(unix)]
pub fn write_gh_stub(bin: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let p = bin.join("gh");
    fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(windows)]
pub fn write_gh_stub(bin: &Path, body: &str) {
    fs::write(bin.join("gh.cmd"), format!("@echo off\r\n{body}\r\n")).unwrap();
}

/// A Claude Code `user` line typed by the owner.
pub fn claude_user(cwd: &str, session: &str, text: &str) -> String {
    json!({"type": "user", "cwd": cwd, "sessionId": session, "timestamp": "2026-03-04T10:00:00Z",
           "message": {"role": "user", "content": text}})
    .to_string()
}

/// Writes `lines` verbatim as `<CLAUDE_CONFIG_DIR>/projects/<rel>`.
pub fn write_claude_log(sb: &Sandbox, rel: &str, lines: &[String]) {
    write(&sb.root.join("claude/projects"), rel, &lines.join("\n"));
}

/// Writes a Codex rollout: a `session_meta` line, then one message per `(role, text)`.
pub fn write_codex_log(sb: &Sandbox, rel: &str, id: &str, cwd: &str, msgs: &[(&str, &str)]) {
    let mut lines = vec![
        json!({"type": "session_meta", "timestamp": "2026-03-05T10:00:00Z",
        "payload": {"id": id, "cwd": cwd}})
        .to_string(),
    ];
    for (role, text) in msgs {
        let kind = if *role == "user" {
            "input_text"
        } else {
            "output_text"
        };
        lines.push(
            json!({"type": "response_item", "timestamp": "2026-03-05T10:00:01Z",
                   "payload": {"type": "message", "role": role,
                               "content": [{"type": kind, "text": text}]}})
            .to_string(),
        );
    }
    write(&sb.root.join("codex/sessions"), rel, &lines.join("\n"));
}

/// The `fbrain` binary: Cargo's path in this package's tests, else the one next to the test binary
/// (the bench crate's tests, built into the same target directory). The test binary sits in
/// `target/debug/deps/` or, with newer Cargo, `target/debug/build/<pkg>/<hash>/`, so look upward.
fn fbrain_exe() -> PathBuf {
    if let Some(p) = option_env!("CARGO_BIN_EXE_fbrain") {
        return p.into();
    }
    let name = format!("fbrain{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .skip(1)
        .map(|d| d.join(&name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("no {name} above {}", exe.display()))
}

/// `p` canonicalised and shown the way fbrain stores and prints paths: on Windows without the
/// `\\?\` prefix that `canonicalize` adds.
pub fn plain_canon(p: &Path) -> String {
    let c = p.canonicalize().unwrap().display().to_string();
    match c.strip_prefix(r"\\?\") {
        Some(plain) if cfg!(windows) => plain.to_string(),
        _ => c,
    }
}

pub fn git(dir: &Path, args: &[&str]) {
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
}

pub fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

pub fn commit_all(dir: &Path, msg: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", msg]);
}

pub struct Mcp {
    pub child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    next: u64,
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Mcp {
    pub fn spawn(sb: &Sandbox, brain: &Path, env: &[(&str, &str)]) -> Mcp {
        let mut cmd = sb.std_cmd();
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .arg("--brain")
            .arg(brain)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    let _ = tx.send(v);
                }
            }
        });
        Mcp {
            child,
            stdin,
            rx,
            next: 1,
        }
    }

    pub fn send(&mut self, v: Value) {
        writeln!(self.stdin, "{v}").unwrap();
        self.stdin.flush().unwrap();
    }

    /// The response to a request; notifications from the server are skipped.
    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let v = self
                .rx
                .recv_timeout(Duration::from_secs(60))
                .expect("no reply from fbrain mcp");
            if v["id"] == id {
                return v;
            }
        }
    }

    pub fn initialize(&mut self, client: &str) -> Value {
        let r = self.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": client, "version": "1.0"},
            }),
        );
        self.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        r
    }

    /// `result` of a tool call, whatever its `isError`.
    pub fn call(&mut self, tool: &str, args: Value) -> Value {
        let r = self.request("tools/call", json!({"name": tool, "arguments": args}));
        assert!(r["error"].is_null(), "{r}");
        r["result"].clone()
    }

    /// The structured payload of a successful call.
    pub fn ok(&mut self, tool: &str, args: Value) -> Value {
        let r = self.call(tool, args);
        assert!(r["isError"] != true, "{r}");
        match r.get("structuredContent") {
            Some(v) if !v.is_null() => v.clone(),
            _ => serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap(),
        }
    }
}

/// One request the stub provider received.
#[derive(Debug, Clone)]
pub struct StubRequest {
    pub path: String,
    /// Header names lower-cased.
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

impl StubRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// A local HTTP server that answers each POST with the next scripted `(status, body)`.
pub struct StubProvider {
    port: u16,
    seen: std::sync::Arc<std::sync::Mutex<Vec<StubRequest>>>,
}

impl StubProvider {
    pub fn start(replies: Vec<(u16, String)>) -> StubProvider {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        let mut replies = replies.into_iter();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut buf = Vec::new();
                let mut byte = [0u8; 1];
                while !buf.ends_with(b"\r\n\r\n") {
                    if stream.read(&mut byte).unwrap_or(0) == 0 {
                        break;
                    }
                    buf.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&buf).to_string();
                let mut lines = head.lines();
                let path = lines
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                let headers: Vec<(String, String)> = lines
                    .filter_map(|l| l.split_once(':'))
                    .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
                    .collect();
                let len: usize = headers
                    .iter()
                    .find(|(k, _)| k == "content-length")
                    .and_then(|(_, v)| v.parse().ok())
                    .unwrap_or(0);
                let mut body = vec![0u8; len];
                let _ = stream.read_exact(&mut body);
                log.lock().unwrap().push(StubRequest {
                    path,
                    headers,
                    body: serde_json::from_slice(&body).unwrap_or(Value::Null),
                });
                let (status, text) = replies
                    .next()
                    .unwrap_or((500, r#"{"error":"no more replies"}"#.to_string()));
                // A 3xx points back at this stub, so a client that follows it is seen.
                let location = if (300..400).contains(&status) {
                    format!("Location: http://127.0.0.1:{port}/moved\r\n")
                } else {
                    String::new()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{location}Content-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                );
            }
        });
        StubProvider { port, seen }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn requests(&self) -> Vec<StubRequest> {
        self.seen.lock().unwrap().clone()
    }
}
