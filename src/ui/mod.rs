//! `fbrain ui`: a small local web server for the owner's browser. Synchronous (`tiny_http`),
//! bound to 127.0.0.1 only, pages rendered here from the same library code the CLI uses, assets
//! compiled into the binary.

mod html;

use crate::brain::Brain;
use anyhow::{anyhow, bail, Result};
use std::process::{Command, Stdio};
use std::sync::Arc;

/// What `fbrain ui` was asked to do.
pub struct Options {
    /// 0 picks a free port.
    pub port: u16,
    /// Open the browser once the server is up.
    pub open: bool,
}

/// An answer before it is written to the socket.
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Reply {
        Reply {
            status,
            headers: vec![("Content-Type", content_type.to_string())],
            body: body.into(),
        }
    }

    pub fn html(status: u16, body: String) -> Reply {
        Reply::new(status, "text/html; charset=utf-8", body)
    }
}

/// Everything a request handler may read.
pub struct State {
    pub brain: Brain,
}

/// The fixed list of static files: the URL path is looked up here and never turned into a
/// filesystem path.
fn asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match path {
        "/assets/app.css" => ("text/css; charset=utf-8", include_bytes!("assets/app.css")),
        "/assets/app.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("assets/app.js"),
        ),
        "/assets/icon.svg" => ("image/svg+xml", include_bytes!("assets/icon.svg")),
        _ => return None,
    })
}

/// Starts the server and serves until the process is interrupted.
pub fn run(brain: Brain, opts: Options) -> Result<()> {
    let server = tiny_http::Server::http(("127.0.0.1", opts.port))
        .map_err(|e| anyhow!("cannot listen on 127.0.0.1:{}: {e}", opts.port))?;
    let Some(addr) = server.server_addr().to_ip() else {
        bail!("the server is not on an IP socket");
    };
    if !addr.ip().is_loopback() {
        bail!("refusing to serve on {addr}: only 127.0.0.1 is allowed");
    }
    let state = Arc::new(State { brain });
    let url = format!("http://127.0.0.1:{}/", addr.port());
    println!("fbrain ui: {url}");
    println!("Press Ctrl-C to stop.");
    if opts.open {
        if let Err(why) = open_browser(&url) {
            println!("could not open a browser ({why}); open the address above yourself");
        }
    }
    for request in server.incoming_requests() {
        let state = Arc::clone(&state);
        // One thread per request: a slow client holds only its own thread.
        std::thread::spawn(move || serve_one(&state, request));
    }
    Ok(())
}

fn serve_one(state: &State, mut request: tiny_http::Request) {
    let reply = handle(state, &mut request);
    let mut response = tiny_http::Response::from_data(reply.body).with_status_code(reply.status);
    for (name, value) in reply.headers {
        if let Ok(h) = tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            response.add_header(h);
        }
    }
    // A client that went away is not our problem.
    let _ = request.respond(response);
}

/// Routes one request.
fn handle(state: &State, request: &mut tiny_http::Request) -> Reply {
    let path = request.url().split('?').next().unwrap_or("/").to_string();
    let method = request.method().clone();
    if method != tiny_http::Method::Get && method != tiny_http::Method::Head {
        return Reply::html(405, html::page("Not allowed", "<p>Method not allowed.</p>"));
    }
    if let Some((kind, bytes)) = asset(&path) {
        return Reply::new(200, kind, bytes);
    }
    match path.as_str() {
        "/" => Reply::html(
            200,
            html::page(
                "Inbox",
                &format!(
                    "<h1>fbrain</h1>
<p>brain: {}</p>",
                    html::esc(&state.brain.config.name)
                ),
            ),
        ),
        _ => Reply::html(404, html::page("Not found", "<p>Not found.</p>")),
    }
}

/// Opens `url` in the user's browser. The error is a short reason for a printed hint.
pub fn open_browser(url: &str) -> std::result::Result<(), String> {
    let mut candidates: Vec<(&str, Vec<&str>)> = Vec::new();
    if cfg!(windows) {
        candidates.push(("cmd", vec!["/c", "start", "", url]));
    } else if cfg!(target_os = "macos") {
        candidates.push(("open", vec![url]));
    } else {
        if is_wsl() {
            candidates.push(("wslview", vec![url]));
            candidates.push(("cmd.exe", vec!["/c", "start", "", url]));
            candidates.push(("explorer.exe", vec![url]));
        }
        candidates.push(("xdg-open", vec![url]));
    }
    let mut last = String::from("no way to open a browser found");
    for (program, args) in candidates {
        match Command::new(program)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                // Reap it when it exits, so no zombie is left behind.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(());
            }
            Err(e) => last = format!("{program}: {e}"),
        }
    }
    Err(last)
}

fn is_wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .is_ok_and(|s| s.to_ascii_lowercase().contains("microsoft"))
}
