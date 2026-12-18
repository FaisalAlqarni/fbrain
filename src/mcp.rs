//! `fbrain mcp`: a stdio MCP server with four tools, a thin client of the resident process.
//! It answers `initialize` and `tools/list` itself, without touching the resident process, and
//! never serves a note the MCP surface may not see (`search::expose`).

use crate::brain::Brain;
use crate::config;
use crate::index::{embed, Index};
use crate::note::FmValue;
use crate::onboard::{self, Scope, Source};
use crate::proposals::{self, Op, ProposalInput};
use crate::search::{self, Filter, Hit, Query, Surface};
use crate::serve::{self, EmbedKind};
use anyhow::{bail, Context, Result};
use rmcp::handler::server::router::prompt::PromptRouter;
use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::model::{
    CallToolResult, ContentBlock, PromptMessage, Role, ServerCapabilities, ServerConfig,
};
use rmcp::schemars::{self, JsonSchema};
use rmcp::service::RequestContext;
use rmcp::{
    prompt, prompt_handler, prompt_router, tool, tool_handler, tool_router, RoleServer,
    ServerHandler, ServiceExt,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Largest `k` a search may ask for.
const MAX_K: usize = 100;
/// How long a call waits for a resident process that is still starting, before it runs
/// keyword-only and says `starting`.
const START_GRACE: Duration = Duration::from_millis(250);
/// Consecutive timeouts that stop the client from calling the resident process for a while.
const BREAKER_AFTER: u32 = 3;
const BREAKER_PAUSE: Duration = Duration::from_secs(60);
/// After a failed start, the next call that wants the resident process tries again after this.
const START_RETRY: Duration = Duration::from_secs(10);
/// How long a call waits for the connection while another call holds it.
const LOCK_WAIT: Duration = Duration::from_secs(2);
/// Largest text arguments, in characters (the body in bytes).
const MAX_TEXT: usize = 2000;
const MAX_BODY: usize = 64 * 1024;
const MAX_SUMMARY: usize = 16_000;
pub(crate) const MAX_CLIENT_NAME: usize = 64;

#[derive(Deserialize, JsonSchema)]
struct SearchParams {
    /// What to look for, in English or Arabic.
    query: String,
    /// How many notes to return (default 10, at most 100).
    k: Option<usize>,
    /// Include superseded, invalidated and expired notes.
    history: Option<bool>,
    /// Judge validity as of this date (YYYY-MM-DD) instead of today.
    as_of: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct GetParams {
    /// A note's path inside the brain, or its name.
    note: String,
    /// Also return the note's outgoing links and backlinks.
    links: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
struct ProposeParams {
    /// What the proposal does to the target.
    op: Op,
    /// Note path inside the brain (the new path for `add`).
    target: String,
    /// The proposed content: the full note for `add` and for `update`. An update replaces the
    /// whole note, so send every section, changed or not.
    body: String,
    /// One line on why.
    rationale: String,
    /// Where this came from: a session id, a file or a URL.
    source: String,
    /// With `supersede`: the note being replaced.
    supersedes: Option<String>,
    /// With `update`: true to confirm that `## ` sections the note has and the body leaves out
    /// are removed. Without it, such an update is refused.
    #[serde(default)]
    drop_sections: bool,
}

#[derive(Deserialize, JsonSchema)]
struct OnboardParams {
    /// `me`, `review`, or a project name.
    scope: String,
    /// For a project: the path of its repo, when it is not mapped in the brain.
    repo: Option<String>,
    /// The ids of the sources the owner allowed.
    consent: Option<Vec<String>>,
}

#[derive(Deserialize, JsonSchema)]
struct OnboardSummaryParams {
    /// The cursor from the last onboard reply.
    cursor: String,
    /// Your summary of the chunk that reply held.
    summary: String,
}

#[derive(Deserialize, JsonSchema)]
struct OnboardPageParams {
    /// A page number from 2 to `pages` of the done reply.
    page: usize,
}

#[derive(Deserialize, JsonSchema)]
struct OnboardPromptArgs {
    /// `me` (default) or a project name.
    scope: Option<String>,
}

impl JsonSchema for Op {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Op".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({"type": "string", "enum": ["add", "update", "supersede", "invalidate"]})
    }
}

/// Why the resident process is not being used.
#[derive(Clone, Copy, PartialEq)]
enum OffKind {
    /// The last start failed; the next call after `until` tries again.
    StartFailed,
    /// Repeated timeouts: the circuit breaker is open.
    Breaker,
    /// An endpoint that is not ours: every call fails until `until`, then tries again.
    Untrusted,
}

/// What the connection to the resident process is doing.
enum Kind {
    Idle,
    Starting,
    Ready,
    /// Not used until `until`; `why` is the last failure.
    Off {
        why: String,
        until: Instant,
        kind: OffKind,
    },
}

/// The MCP server's one connection to the resident process. A client that failed or timed out
/// is dropped and replaced, so a call never reuses a connection in an unknown state, and
/// repeated timeouts stop the calls for a while instead of piling up helper threads.
struct Resident {
    kind: Mutex<Kind>,
    changed: Condvar,
    /// Held for the whole call, so calls take turns.
    client: Mutex<Option<serve::Client>>,
    model: Mutex<String>,
    timeouts: AtomicU32,
}

/// What a call to the resident process came to. A failure that must not be hidden behind
/// keyword hits (an untrusted endpoint, a request the server rejected) is an `Err` instead.
enum Outcome<T> {
    Done(T),
    /// Not used, and why: still starting, busy, off, or a call that failed in transit.
    Off(String),
}

fn remaining(until: Instant) -> u64 {
    until.saturating_duration_since(Instant::now()).as_secs() + 1
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Resident {
    fn new() -> Resident {
        Resident {
            kind: Mutex::new(Kind::Idle),
            changed: Condvar::new(),
            client: Mutex::new(None),
            model: Mutex::new(String::new()),
            timeouts: AtomicU32::new(0),
        }
    }

    fn set(&self, k: Kind) {
        *lock(&self.kind) = k;
        self.changed.notify_all();
    }

    /// Starts connecting on a helper thread, so no tool call waits for a slow start.
    fn start(self: &Arc<Self>, model_id: &str) {
        *lock(&self.kind) = Kind::Starting;
        let me = Arc::clone(self);
        let id = model_id.to_string();
        std::thread::spawn(move || match serve::Client::connect_or_start(&id) {
            Ok(c) => {
                *lock(&me.client) = Some(c);
                me.set(Kind::Ready);
            }
            Err(e) => {
                eprintln!("fbrain mcp: the resident process did not start: {e:#}");
                let untrusted = serve::is_untrusted(&e);
                me.set(Kind::Off {
                    why: format!("resident process unavailable: {e:#}"),
                    until: Instant::now()
                        + if untrusted {
                            BREAKER_PAUSE
                        } else {
                            START_RETRY
                        },
                    kind: if untrusted {
                        OffKind::Untrusted
                    } else {
                        OffKind::StartFailed
                    },
                });
            }
        });
    }

    /// Runs `f` on the connection. With `may_start`, an absent resident process is started.
    /// `Err` is for what must not be answered with keyword hits: an endpoint that is not ours
    /// and a request the server rejected.
    fn with<T>(
        self: &Arc<Self>,
        model_id: &str,
        may_start: bool,
        f: impl FnOnce(&mut serve::Client) -> Result<T>,
    ) -> Result<Outcome<T>> {
        if *lock(&self.model) != model_id {
            // Another brain uses another model: that needs another connection.
            *lock(&self.client) = None;
            *lock(&self.model) = model_id.to_string();
            *lock(&self.kind) = Kind::Idle;
        }
        let mut kind = lock(&self.kind);
        if matches!(&*kind, Kind::Off { until, .. } if Instant::now() >= *until) {
            *kind = Kind::Idle;
        }
        if matches!(&*kind, Kind::Idle) {
            if !may_start {
                return Ok(Outcome::Off("the resident process was not started".into()));
            }
            drop(kind);
            self.start(model_id);
            kind = lock(&self.kind);
        }
        if matches!(&*kind, Kind::Starting) {
            kind = self
                .changed
                .wait_timeout_while(kind, START_GRACE, |k| matches!(k, Kind::Starting))
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        match &*kind {
            Kind::Starting => return Ok(Outcome::Off("resident process starting".into())),
            Kind::Off {
                why,
                until,
                kind: OffKind::Untrusted,
            } => {
                let _ = until;
                bail!("{why}")
            }
            Kind::Off { why, until, .. } => {
                return Ok(Outcome::Off(format!(
                    "{why}; retrying in {} s",
                    remaining(*until)
                )))
            }
            Kind::Idle => return Ok(Outcome::Off("the resident process went away".into())),
            Kind::Ready => {}
        }
        drop(kind);
        // Calls take turns, but a call does not queue behind a hung one.
        let deadline = Instant::now() + LOCK_WAIT;
        let mut slot = loop {
            match self.client.try_lock() {
                Ok(g) => break g,
                Err(std::sync::TryLockError::Poisoned(p)) => break p.into_inner(),
                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                Err(_) => {
                    return Ok(Outcome::Off(
                        "resident process busy with another call".into(),
                    ))
                }
            }
        };
        let Some(client) = slot.as_mut() else {
            self.set(Kind::Idle);
            return Ok(Outcome::Off(
                "the resident process connection was replaced".into(),
            ));
        };
        match f(client) {
            Ok(v) => {
                self.timeouts.store(0, Ordering::SeqCst);
                Ok(Outcome::Done(v))
            }
            // The server answered, so the connection is fine and the request is the problem.
            Err(e) if serve::is_rejected(&e) => Err(e),
            Err(e) => {
                // Whatever else went wrong, this connection is not used again.
                *slot = None;
                drop(slot);
                let why = format!("{e:#}");
                eprintln!("fbrain mcp: resident process call failed: {why}");
                if serve::is_untrusted(&e) {
                    self.set(Kind::Idle);
                    return Err(e);
                }
                if serve::is_timeout(&e) {
                    if self.timeouts.fetch_add(1, Ordering::SeqCst) + 1 >= BREAKER_AFTER {
                        self.timeouts.store(0, Ordering::SeqCst);
                        self.set(Kind::Off {
                            why: format!("resident process stopped answering: {why}"),
                            until: Instant::now() + BREAKER_PAUSE,
                            kind: OffKind::Breaker,
                        });
                        return Ok(Outcome::Off(format!(
                            "resident process stopped answering: {why}; retrying in {} s",
                            BREAKER_PAUSE.as_secs()
                        )));
                    }
                } else {
                    self.timeouts.store(0, Ordering::SeqCst);
                }
                self.set(Kind::Idle);
                Ok(Outcome::Off(format!("resident process call failed: {why}")))
            }
        }
    }

    fn label(&self) -> Option<&'static str> {
        match &*lock(&self.kind) {
            Kind::Ready => Some("running"),
            Kind::Starting => Some("starting"),
            _ => None,
        }
    }

    /// The breaker as `health` shows it.
    fn breaker(&self) -> Value {
        match &*lock(&self.kind) {
            Kind::Off {
                why,
                until,
                kind: OffKind::Breaker,
            } => json!({"state": "open", "until_s": remaining(*until), "reason": why}),
            _ => json!({"state": "closed"}),
        }
    }
}

/// The scope and repo of an onboarding session.
type OnboardingContext = (Scope, Option<PathBuf>);
type OnboardCache = HashMap<(Scope, Option<String>), Vec<Source>>;

/// The search, get and propose logic and the onboarding slot, shared by the MCP server and the
/// built-in onboarding driver.
#[derive(Clone)]
pub(crate) struct Tools {
    brain_arg: Option<String>,
    resident: Arc<Resident>,
    /// The scope and repo of the onboarding session, so a BRIEF proposed in it maps its repo.
    onboarding: Arc<Mutex<Option<OnboardingContext>>>,
}

#[derive(Clone)]
struct Fbrain {
    tools: Tools,
    /// Sources collected on this connection, by `(scope, repo)`, so a later call reuses them.
    onboard: Arc<Mutex<OnboardCache>>,
    /// The running onboarding session of this connection; a new `onboard` with consent replaces it.
    session: Arc<Mutex<Option<onboard::Session>>>,
    tool_router: ToolRouter<Fbrain>,
    prompt_router: PromptRouter<Fbrain>,
}

/// The MCP client's name, cut to a safe length; `mcp` when it gave none.
fn client_name(ctx: &RequestContext<RoleServer>) -> String {
    ctx.peer
        .peer_info()
        .map(|i| {
            i.client_info
                .name
                .trim()
                .chars()
                .take(MAX_CLIENT_NAME)
                .collect::<String>()
        })
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "mcp".into())
}

fn text_error(msg: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(msg.into())])
}

/// A finished tool: its JSON, or the error text for the agent.
fn finish(r: Result<Value>) -> CallToolResult {
    match r {
        Ok(v) => CallToolResult::structured(v),
        Err(e) => text_error(format!("{e:#}")),
    }
}

async fn blocking(f: impl FnOnce() -> Result<Value> + Send + 'static) -> CallToolResult {
    match tokio::task::spawn_blocking(f).await {
        Ok(r) => finish(r),
        Err(e) => text_error(format!("the tool stopped unexpectedly: {e}")),
    }
}

#[tool_router]
impl Fbrain {
    /// Search the brain's notes. Returns hits with a snippet and why each matched, and whether
    /// meaning-based search was on.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn search(&self, Parameters(p): Parameters<SearchParams>) -> CallToolResult {
        let me = self.clone();
        blocking(move || me.tools.do_search(p)).await
    }

    /// Read one note by path or name.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn get(&self, Parameters(p): Parameters<GetParams>) -> CallToolResult {
        let me = self.clone();
        blocking(move || me.tools.do_get(p)).await
    }

    /// Propose a change. This writes one file to the brain's inbox and lists notes that may
    /// conflict; only the user approves it. An update replaces the whole note: send the full
    /// note with your change, not only the changed sections.
    #[tool(annotations(
        read_only_hint = false,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn propose(
        &self,
        Parameters(p): Parameters<ProposeParams>,
        ctx: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let by = client_name(&ctx);
        let me = self.clone();
        blocking(move || me.tools.do_propose(p, by)).await
    }

    /// Start onboarding: list the sources fbrain would read for a scope, with sizes. Show the
    /// list to the owner before anything is used.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn onboard(
        &self,
        Parameters(p): Parameters<OnboardParams>,
        ctx: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let me = self.clone();
        let model = client_name(&ctx);
        blocking(move || me.do_onboard(p, model)).await
    }

    /// Send your summary of the chunk the last onboard reply held. Returns the next chunk, or
    /// every summary after the last one.
    #[tool(annotations(read_only_hint = false, open_world_hint = false))]
    async fn onboard_summary(
        &self,
        Parameters(p): Parameters<OnboardSummaryParams>,
    ) -> CallToolResult {
        let me = self.clone();
        blocking(move || me.do_onboard_summary(p)).await
    }

    /// Read page 2 or later of the summaries when the done reply says `pages` is more than 1.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn onboard_page(&self, Parameters(p): Parameters<OnboardPageParams>) -> CallToolResult {
        let me = self.clone();
        blocking(move || me.do_onboard_page(p)).await
    }

    /// Report the brain, note count, resident process, model, index age and a timed search.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn health(&self) -> CallToolResult {
        let me = self.clone();
        blocking(move || me.tools.do_health()).await
    }
}

/// The project other than `project` whose mapped repos include `canon`, if any.
pub(crate) fn mapped_to_other(brain: &Brain, project: &str, canon: &str) -> Option<String> {
    brain
        .config
        .projects
        .0
        .iter()
        .filter(|(name, _)| name != project)
        .find(|(_, repos)| {
            repos
                .iter()
                .any(|r| std::fs::canonicalize(r).is_ok_and(|c| config::plain_path(&c) == canon))
        })
        .map(|(name, _)| name.clone())
}

/// One user message that starts onboarding for `scope`.
fn onboard_message(scope: &str) -> Vec<PromptMessage> {
    let repo = if matches!(scope, "me" | "review") {
        ""
    } else {
        ", with repo set to the current working directory"
    };
    vec![PromptMessage::new_text(
        Role::User,
        format!(
            "Call the fbrain onboard tool with scope \"{scope}\"{repo}. Follow the instructions \
             and next steps it returns."
        ),
    )]
}

#[prompt_router]
impl Fbrain {
    /// Draft notes about you, or about one project, from your repos and history.
    #[prompt(name = "onboard")]
    fn onboard_prompt(&self, Parameters(a): Parameters<OnboardPromptArgs>) -> Vec<PromptMessage> {
        onboard_message(a.scope.as_deref().unwrap_or("me"))
    }

    /// Review stale notes against the history since they were written.
    #[prompt(name = "review")]
    fn review_prompt(&self) -> Vec<PromptMessage> {
        onboard_message("review")
    }
}

#[tool_handler(router = self.tool_router)]
#[prompt_handler(router = self.prompt_router)]
impl ServerHandler for Fbrain {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_prompts()
                .build(),
        )
        .with_instructions(
            "Search and read the user's notes, decisions and memory with search and get. \
                 Record a lesson, decision or status change with propose; it goes to an inbox \
                 and only the user approves it. Do not use this for code search. To draft notes about the user or a project, \
                 call onboard and show its source list to the user.",
        )
    }
}

impl Tools {
    pub(crate) fn new(brain_arg: Option<String>) -> Tools {
        Tools {
            brain_arg,
            resident: Arc::new(Resident::new()),
            onboarding: Arc::default(),
        }
    }

    fn brain(&self) -> Result<(Brain, String)> {
        let cwd = std::env::current_dir()?;
        let r = config::resolve_brain(self.brain_arg.as_deref(), &cwd)?;
        let mut brain = Brain::open(&r.path)?;
        brain.path = brain.path.canonicalize().unwrap_or(brain.path);
        Ok((brain, r.name))
    }

    /// The index built in this process without a model. It re-reads only changed files, so
    /// a note added or approved a moment ago is in it.
    fn keyword_index(&self, brain: &Brain) -> Result<Index> {
        Index::load_or_build(brain, &config::cache_dir()?, false, None)
    }

    /// Runs on the resident process when the model is there, else says why not.
    fn relay<T>(
        &self,
        brain: &Brain,
        may_start: bool,
        f: impl FnOnce(&mut serve::Client) -> Result<T>,
    ) -> Result<Outcome<T>> {
        let id = config::model_id(Some(brain));
        if !embed::is_downloaded(&config::cache_dir()?, &id)? {
            return Ok(Outcome::Off(
                "model not downloaded, run fbrain doctor --fix".into(),
            ));
        }
        self.resident.with(&id, may_start, f)
    }

    /// Hits, and why they are keyword-only (`None` when the resident process answered).
    fn search_hits(
        &self,
        brain: &Brain,
        q: &Query,
        may_start: bool,
    ) -> Result<(Vec<Hit>, Option<String>)> {
        let why = match self.relay(brain, may_start, |c| c.search(&brain.path, q))? {
            Outcome::Done(h) => return Ok((h, None)),
            Outcome::Off(w) => w,
        };
        eprintln!("fbrain mcp: semantic search off: {why}");
        let index = self.keyword_index(brain)?;
        Ok((search::search(&index, q, None)?, Some(why)))
    }

    fn do_search(&self, p: SearchParams) -> Result<Value> {
        check_len("query", &p.query, MAX_TEXT)?;
        if let Some(d) = &p.as_of {
            let ok = d.len() == 10
                && d.bytes().enumerate().all(|(i, b)| {
                    if i == 4 || i == 7 {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                });
            if !ok {
                bail!("as_of must be YYYY-MM-DD");
            }
        }
        let (brain, _) = self.brain()?;
        let mut q = Query::new(
            &p.query,
            Filter {
                history: p.history.unwrap_or(false),
                as_of: p.as_of,
                statuses: None,
            },
        );
        q.k = p.k.unwrap_or(10).clamp(1, MAX_K);
        q.budget_tokens = config::token_budget(Some(&brain));
        q.surface = Surface::Mcp;
        let (hits, off) = self.search_hits(&brain, &q, true)?;
        Ok(with_semantic(json!({"hits": hits}), off))
    }

    fn do_get(&self, p: GetParams) -> Result<Value> {
        check_len("note", &p.note, MAX_TEXT)?;
        let (brain, _) = self.brain()?;
        let missing = || anyhow::anyhow!("note not found: {}", p.note);
        let found = brain.find(&p.note)?.ok_or_else(missing)?;
        let text = std::fs::read_to_string(&found.abs_path)
            .with_context(|| format!("cannot read {}", found.rel_path))?;
        let n = crate::note::Note::parse(&found.rel_path, &text);
        if !search::expose(&n, Surface::Mcp) {
            return Err(missing());
        }
        let mut v = json!({
            "rel_path": n.rel_path,
            "title": n.title,
            "status": n.fm.status,
            "frontmatter": n.fm,
            "body": n.body,
        });
        if p.links.unwrap_or(false) {
            let index = self.keyword_index(&brain)?;
            let (out, back) = crate::cli::link_info(&index, &n.rel_path, Surface::Mcp);
            v["outgoing"] = json!(out);
            v["backlinks"] = json!(back);
        }
        Ok(v)
    }

    fn do_propose(&self, p: ProposeParams, by: String) -> Result<Value> {
        check_len("target", &p.target, MAX_TEXT)?;
        check_len("rationale", &p.rationale, MAX_TEXT)?;
        check_len("source", &p.source, MAX_TEXT)?;
        if let Some(s) = &p.supersedes {
            check_len("supersedes", s, MAX_TEXT)?;
        }
        if p.body.len() > MAX_BODY {
            bail!("body is longer than {MAX_BODY} bytes");
        }
        let (brain, _) = self.brain()?;
        let drop_sections = p.drop_sections;
        let input = ProposalInput {
            op: p.op,
            target: p.target,
            supersedes: p.supersedes,
            body: p.body,
            proposed_by: by,
            source: p.source,
            rationale: p.rationale,
            extra: Vec::new(),
        };
        let input = self.with_map_repo(input);
        let input = proposals::check(&brain, input)?;
        proposals::check_sections(&brain, &input, Surface::Mcp, drop_sections)?;
        // The resident process refreshes the embedded cache; this process only reads it.
        // Whatever keeps the check keyword-only is recorded, never dropped.
        let off: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
        let note_off = |why: String| {
            off.borrow_mut().get_or_insert(why);
        };
        let id = config::model_id(Some(&brain));
        let embedded = match self.relay(&brain, true, |c| c.reindex(&brain.path, false))? {
            Outcome::Done(_) => {
                let i = Index::load_embedded(&brain, &config::cache_dir()?, &id)?;
                if i.is_none() {
                    note_off("the embedded index is not available".into());
                }
                i
            }
            Outcome::Off(why) => {
                note_off(why);
                None
            }
        };
        let index = match embedded {
            Some(i) => i,
            None => self.keyword_index(&brain)?,
        };
        let mut embed_text = |text: &str| {
            Ok(
                match self.relay(&brain, true, |c| {
                    c.embed(&[text.to_string()], EmbedKind::Document)
                })? {
                    Outcome::Done(mut v) => Ok(v.remove(0)),
                    Outcome::Off(why) => {
                        note_off(why.clone());
                        Err(why)
                    }
                },
            )
        };
        let p = proposals::propose_with(&brain, &index, input, Surface::Mcp, &mut embed_text)?;
        Ok(with_semantic(
            json!({
                "id": p.id,
                "rel_path": p.rel_path,
                "conflicts": p.conflicts,
                "conflicts_protected": p.conflicts_protected,
            }),
            off.into_inner(),
        ))
    }

    /// Runs `search`, `get` or `propose` with JSON arguments, as the built-in driver does.
    pub(crate) fn call(&self, name: &str, args: Value, by: &str) -> Result<Value> {
        fn parse<T: serde::de::DeserializeOwned>(name: &str, args: Value) -> Result<T> {
            serde_json::from_value(args).with_context(|| format!("bad arguments for {name}"))
        }
        match name {
            "search" => self.do_search(parse(name, args)?),
            "get" => self.do_get(parse(name, args)?),
            "propose" => self.do_propose(parse(name, args)?, by.to_string()),
            other => bail!("unknown tool: {other}"),
        }
    }

    /// The three tools as the built-in driver sends them: one flat schema each, no `$ref`.
    pub(crate) fn specs() -> Vec<onboard::llm::ToolSpec> {
        fn schema<T: JsonSchema>() -> Value {
            let mut s = schemars::generate::SchemaSettings::draft2020_12()
                .with(|s| s.inline_subschemas = true)
                .into_generator()
                .into_root_schema_for::<T>()
                .to_value();
            if let Some(o) = s.as_object_mut() {
                o.remove("$schema");
            }
            s
        }
        let spec = |name: &str, description: &str, schema| onboard::llm::ToolSpec {
            name: name.into(),
            description: description.into(),
            schema,
        };
        // Same text as the doc comments of the tool methods above.
        vec![
            spec(
                "search",
                "Search the brain's notes. Returns hits with a snippet and why each matched, and \
                 whether meaning-based search was on.",
                schema::<SearchParams>(),
            ),
            spec(
                "get",
                "Read one note by path or name.",
                schema::<GetParams>(),
            ),
            spec(
                "propose",
                "Propose a change. This writes one file to the brain's inbox and lists notes that \
                 may conflict; only the user approves it.",
                schema::<ProposeParams>(),
            ),
        ]
    }

    pub(crate) fn set_onboarding(&self, scope: Scope, repo: Option<PathBuf>) {
        *lock(&self.onboarding) = Some((scope, repo));
    }

    /// Adds `map_repo` to a BRIEF proposal for the project of the onboarding session.
    fn with_map_repo(&self, mut input: ProposalInput) -> ProposalInput {
        if let Some((Scope::Project(p), Some(repo))) = &*lock(&self.onboarding) {
            if matches!(input.op, Op::Add | Op::Update)
                && input.target == format!("projects/{p}/BRIEF.md")
            {
                input
                    .extra
                    .push(("map_repo".into(), FmValue::Str(config::plain_path(repo))));
            }
        }
        input
    }
}

impl Fbrain {
    /// The next chunk, or after the last one the done reply: page 1 of the summaries, the
    /// existing notes and the drafting instructions.
    fn onboard_reply(&self, session: &onboard::Session, first: bool) -> Result<Value> {
        if !session.is_done() {
            return session.reply(first);
        }
        let (brain, _) = self.tools.brain()?;
        let repo = session.repo.as_deref().map(Path::new);
        let mut v = onboard::done_reply(&brain, &session.scope, repo, session.summaries())?;
        let pages = onboard::pages(session.summaries(), self.reserved(session)?);
        v["summaries"] = Value::Array(
            v["summaries"]
                .as_array()
                .map_or_else(Vec::new, |all| all[pages[0].clone()].to_vec()),
        );
        v["instructions"] = json!(onboard::DRAFT);
        v["page"] = json!(1);
        v["pages"] = json!(pages.len());
        Ok(v)
    }

    /// Characters of page 1 that are not summaries: the notes, the paths and the instructions.
    fn reserved(&self, session: &onboard::Session) -> Result<usize> {
        let (brain, _) = self.tools.brain()?;
        let repo = session.repo.as_deref().map(Path::new);
        let bare = onboard::done_reply(&brain, &session.scope, repo, &[])?;
        Ok(bare.to_string().chars().count() + onboard::DRAFT.chars().count())
    }

    fn do_onboard_page(&self, p: OnboardPageParams) -> Result<Value> {
        let held = lock(&self.session);
        let session = held
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no onboarding session; call onboard first"))?;
        let pages = onboard::pages(session.summaries(), self.reserved(session)?);
        let range = p
            .page
            .checked_sub(1)
            .and_then(|i| pages.get(i))
            .ok_or_else(|| anyhow::anyhow!("no page {}; pages are 1 to {}", p.page, pages.len()))?;
        let summaries: Vec<Value> = session.summaries()[range.clone()]
            .iter()
            .map(|(source, n, summary)| json!({"source": source, "n": n, "summary": summary}))
            .collect();
        Ok(json!({"page": p.page, "pages": pages.len(), "summaries": summaries}))
    }

    fn do_onboard_summary(&self, p: OnboardSummaryParams) -> Result<Value> {
        check_len("summary", &p.summary, MAX_SUMMARY)?;
        if p.summary.trim().is_empty() {
            bail!("summary is empty");
        }
        let mut held = lock(&self.session);
        let session = held
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("unknown cursor; call onboard again"))?;
        session.answer(&p.cursor, &p.summary, &onboard::Cache::open()?)?;
        self.onboard_reply(session, false)
    }

    fn do_onboard(&self, p: OnboardParams, model: String) -> Result<Value> {
        check_len("scope", &p.scope, MAX_TEXT)?;
        if let Some(r) = &p.repo {
            check_len("repo", r, MAX_TEXT)?;
        }
        let scope = Scope::parse(&p.scope)?;
        let (brain, _) = self.tools.brain()?;
        let mut p = p;
        if let (Scope::Project(name), Some(repo)) = (&scope, &p.repo) {
            // A repo that does not exist is left as given; collecting its sources fails on it.
            if let Ok(canon) = std::fs::canonicalize(repo) {
                let canon = config::plain_path(&canon);
                if let Some(other) = mapped_to_other(&brain, name, &canon) {
                    bail!("repo {canon} is already mapped to project {other}");
                }
                p.repo = Some(canon);
            }
        }
        let key = (scope.clone(), p.repo.clone());
        let mut kept = lock(&self.onboard);
        // The snapshot serves the consent call that follows a list; every list starts afresh.
        if p.consent.is_none() || !kept.contains_key(&key) {
            let mut sources = onboard::collect(&brain, &scope, p.repo.as_deref().map(Path::new))?;
            onboard::note_cuts(&mut sources, onboard::chunk_tokens());
            kept.insert(key.clone(), sources);
        }
        if let Some(consent) = &p.consent {
            let all = &kept[&key];
            let known: Vec<&str> = all.iter().map(|s| s.id.as_str()).collect();
            onboard::session::check_consent(consent, &known)?;
            let allowed: Vec<Source> = all
                .iter()
                .filter(|s| consent.contains(&s.id))
                .cloned()
                .collect();
            let chunks = onboard::chunks(&allowed, onboard::chunk_tokens());
            let repo = p.repo.as_deref().map(PathBuf::from);
            let session = onboard::Session::start(
                scope.clone(),
                p.repo,
                chunks,
                model,
                &onboard::Cache::open()?,
            )?;
            let reply = self.onboard_reply(&session, true)?;
            self.tools.set_onboarding(scope, repo);
            *lock(&self.session) = Some(session);
            return Ok(reply);
        }
        let sources: Vec<Value> = kept[&key]
            .iter()
            .map(|s| {
                json!({"id": s.id, "kind": s.kind, "label": s.label,
                       "bytes": s.bytes(), "items": s.items.len()})
            })
            .collect();
        let mut reply = json!({
            "scope": p.scope,
            "sources": sources,
            "next": "Show the owner every source with its size, and say that the sources they \
                     allow will be sent to your model. Present every sessions:* source as off \
                     unless the owner turns it on. Then call onboard again with consent set to \
                     the ids the owner chose.",
        });
        if scope == Scope::Review {
            reply["items"] = json!(onboard::session::review_items(&brain)?);
        }
        Ok(reply)
    }
}

impl Tools {
    fn do_health(&self) -> Result<Value> {
        let (brain, name) = self.brain()?;
        let cache = config::cache_dir()?;
        let id = config::model_id(Some(&brain));
        // Before the index below is refreshed, so a brain with no cache reads as unknown.
        let age = Index::cache_age_s(&brain, &cache);
        let mut q = Query::new("fbrain", Filter::default());
        q.surface = Surface::Mcp;
        let start = Instant::now();
        let (_, off) = self.search_hits(&brain, &q, false)?;
        let search_ms = start.elapsed().as_millis() as u64;
        let index = self.keyword_index(&brain)?;
        let notes = index
            .files()
            .filter(|(_, f)| search::exposed(f, Surface::Mcp))
            .count();
        let mut server_error = None;
        let server = match self.resident.label() {
            Some(l) => l,
            None => match serve::status_if_running(&id) {
                Ok(Some(_)) => "running",
                Ok(None) => "unavailable",
                Err(e) => {
                    server_error = Some(format!("{e:#}"));
                    "unavailable"
                }
            },
        };
        let mut v = with_semantic(
            json!({
                "brain": name,
                "notes": notes,
                "server": server,
                "model": if embed::is_downloaded(&cache, &id)? { "loaded" } else { "missing" },
                "index_age_s": age,
                "search_ms": search_ms,
                "search_kind": if off.is_none() { "semantic" } else { "keyword" },
                "breaker": self.resident.breaker(),
            }),
            off,
        );
        if let Some(e) = server_error {
            v["server_error"] = json!(e);
        }
        Ok(v)
    }
}

/// `semantic: true`, or `semantic: false` with the reason the result is keyword-only.
fn with_semantic(mut v: Value, off: Option<String>) -> Value {
    v["semantic"] = json!(off.is_none());
    if let Some(why) = off {
        v["semantic_reason"] = json!(why);
    }
    v
}

/// Tool arguments are cut off before any work, so a client cannot make a huge write or query.
fn check_len(field: &str, v: &str, max: usize) -> Result<()> {
    if v.chars().count() > max {
        bail!("{field} is longer than {max} characters");
    }
    Ok(())
}

/// Serves MCP on stdin and stdout until the client closes them.
pub fn run(brain_arg: Option<&str>) -> Result<()> {
    let server = Fbrain {
        tools: Tools::new(brain_arg.map(str::to_string)),
        onboard: Arc::default(),
        session: Arc::default(),
        tool_router: Fbrain::tool_router(),
        prompt_router: Fbrain::prompt_router(),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .context("cannot start the async runtime")?;
    let done: Result<()> = rt.block_on(async {
        let running = server
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|e| anyhow::anyhow!("cannot start the MCP server: {e}"))?;
        running
            .waiting()
            .await
            .map_err(|e| anyhow::anyhow!("the MCP server stopped: {e}"))?;
        Ok(())
    });
    // Helper threads may still be blocked on the resident process; do not wait for them.
    rt.shutdown_background();
    if let Err(e) = &done {
        bail!("{e:#}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_specs_inline_every_subschema() {
        let specs = Tools::specs();
        assert_eq!(specs.len(), 3);
        for s in &specs {
            let text = s.schema.to_string();
            assert!(!text.contains("$ref") && !text.contains("$defs"), "{text}");
            assert_eq!(s.schema["type"], "object", "{text}");
        }
        assert!(specs[2].schema.to_string().contains("supersede"));
    }

    #[test]
    fn a_call_does_not_queue_behind_a_call_that_holds_the_connection() {
        let r = Arc::new(Resident::new());
        *lock(&r.model) = "m".into();
        *lock(&r.kind) = Kind::Ready;
        let held = Arc::clone(&r);
        let (tx, rx) = std::sync::mpsc::channel();
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let t = std::thread::spawn(move || {
            let _slot = lock(&held.client);
            tx.send(()).unwrap();
            let _ = wait.recv();
        });
        rx.recv().unwrap();
        let start = Instant::now();
        let out = r.with("m", true, |_| Ok(1)).unwrap();
        let waited = start.elapsed();
        done.send(()).unwrap();
        t.join().unwrap();
        assert!(matches!(&out, Outcome::Off(w) if w.contains("busy")));
        assert!(waited >= LOCK_WAIT && waited < LOCK_WAIT * 2, "{waited:?}");
    }
}
