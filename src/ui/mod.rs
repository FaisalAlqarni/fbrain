//! `fbrain ui`: a small local web server for the owner's browser. Synchronous (`tiny_http`),
//! bound to 127.0.0.1 only, pages rendered here from the same library code the CLI uses, assets
//! compiled into the binary.
//!
//! There is no login: whoever can reach 127.0.0.1 and opens the address may use every page. The
//! only checks are the invisible ones against other websites in the owner's browser (`security`).

mod data;
mod html;
mod inbox;
mod prefs;
mod security;
mod views;

use crate::brain::Brain;
use anyhow::{anyhow, bail, Result};
use prefs::Theme;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use views::Screen;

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

    /// A short page saying why a request was refused.
    pub fn refuse(status: u16, title: &str, text: &str) -> Reply {
        Reply::html(status, views::message(title, text))
    }

    pub fn redirect(location: &str) -> Reply {
        let mut r = Reply::new(303, "text/plain; charset=utf-8", "");
        r.headers.push(("Location", location.to_string()));
        r
    }

    fn allow(mut self, methods: &str) -> Reply {
        self.headers.push(("Allow", methods.to_string()));
        self
    }
}

/// Everything a request handler may read.
pub struct State {
    pub brain: Brain,
    pub port: u16,
    /// fbrain's cache folder: the UI keeps its preferences here (never in the brain) and reads
    /// the index age from it.
    cache_dir: PathBuf,
}

impl State {
    /// What a page needs, read fresh for each request.
    fn ctx(&self) -> views::Ctx {
        views::Ctx {
            theme: prefs::load(&self.cache_dir),
            brain: self.brain.config.name.clone(),
            inbox: data::inbox_count(&self.brain),
            auto: data::auto_count(&self.brain),
            index: data::index_status(&self.brain, &self.cache_dir),
        }
    }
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
    let state = Arc::new(State {
        brain,
        port: addr.port(),
        cache_dir: crate::config::cache_dir()?,
    });
    let url = format!("http://127.0.0.1:{}/", state.port);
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
    let mut reply = handle(state, &mut request);
    security::harden(&mut reply);
    let mut response = tiny_http::Response::from_data(reply.body).with_status_code(reply.status);
    for (name, value) in reply.headers {
        if let Ok(h) = tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            response.add_header(h);
        }
    }
    // A client that went away is not our problem.
    let _ = request.respond(response);
}

/// The values of header `name`, in order.
fn header_values(request: &tiny_http::Request, name: &str) -> Vec<String> {
    request
        .headers()
        .iter()
        .filter(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().to_string())
        .collect()
}

/// Routes one request: Host first, then the page, asset or write.
fn handle(state: &State, request: &mut tiny_http::Request) -> Reply {
    use tiny_http::Method;
    if !security::host_ok(&header_values(request, "Host"), state.port) {
        return Reply::refuse(
            421,
            "Wrong address",
            "This server answers only on its own 127.0.0.1 or localhost address.",
        );
    }
    let url = request.url().to_string();
    let path = url.split_once('?').map_or(url.as_str(), |(p, _)| p);
    // `/inbox` is the same page as `/`.
    let path = if path == "/inbox" { "/" } else { path };
    let method = request.method().clone();
    let reading = method == Method::Get || method == Method::Head;

    if let Some((kind, bytes)) = asset(path) {
        return if reading {
            Reply::new(200, kind, bytes)
        } else {
            method_not_allowed("GET, HEAD")
        };
    }
    if path == "/settings/theme" {
        return if method == Method::Post {
            post_theme(state, request)
        } else {
            method_not_allowed("POST")
        };
    }
    match Screen::from_path(path) {
        Some(Screen::Inbox) if reading => {
            let body = format!(
                "{}{}",
                views::heading("Inbox"),
                inbox::render(&state.brain, "")
            );
            Reply::html(
                200,
                views::frame(Screen::Inbox, "Inbox", &state.ctx(), "wide", "", &body),
            )
        }
        Some(screen) if reading => Reply::html(200, views::screen(screen, &state.ctx())),
        Some(_) => method_not_allowed("GET, HEAD"),
        None => Reply::refuse(404, "Not found", "There is nothing at this address."),
    }
}

fn method_not_allowed(allow: &str) -> Reply {
    Reply::refuse(405, "Not allowed", "That method is not allowed here.").allow(allow)
}

/// `POST /settings/theme`: the one write route. It must come from this server's own page.
fn post_theme(state: &State, request: &mut tiny_http::Request) -> Reply {
    if !security::origin_ok(&header_values(request, "Origin"), state.port) {
        return Reply::refuse(403, "Refused", "The request did not come from this page.");
    }
    let is_form = header_values(request, "Content-Type").iter().any(|c| {
        c.split(';').next().is_some_and(|m| {
            m.trim()
                .eq_ignore_ascii_case("application/x-www-form-urlencoded")
        })
    });
    if !is_form {
        return Reply::refuse(415, "Refused", "Unsupported content type.");
    }
    if request
        .body_length()
        .is_some_and(|n| n > security::MAX_BODY)
    {
        return Reply::refuse(413, "Too large", "The request is too large.");
    }
    let mut body = Vec::new();
    let limit = security::MAX_BODY as u64 + 1;
    if request
        .as_reader()
        .take(limit)
        .read_to_end(&mut body)
        .is_err()
        || body.len() > security::MAX_BODY
    {
        return Reply::refuse(413, "Too large", "The request is too large.");
    }
    let theme = url::form_urlencoded::parse(&body)
        .find(|(k, _)| k == "theme")
        .and_then(|(_, v)| Theme::parse(&v));
    let Some(theme) = theme else {
        return Reply::refuse(400, "Refused", "Unknown theme.");
    };
    match prefs::save(&state.cache_dir, theme) {
        Ok(()) => Reply::redirect("/settings"),
        Err(_) => Reply::refuse(500, "Error", "Could not save the preference."),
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
