//! The pages. Every dynamic value goes through `html::esc`.

use super::html::{esc, page};
use super::prefs::Theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Inbox,
    Auto,
    Notes,
    Search,
    Health,
    Stats,
    Settings,
}

impl Screen {
    pub const ALL: [Screen; 7] = [
        Screen::Inbox,
        Screen::Auto,
        Screen::Notes,
        Screen::Search,
        Screen::Health,
        Screen::Stats,
        Screen::Settings,
    ];

    pub fn path(self) -> &'static str {
        match self {
            Screen::Inbox => "/",
            Screen::Auto => "/auto",
            Screen::Notes => "/notes",
            Screen::Search => "/search",
            Screen::Health => "/health",
            Screen::Stats => "/stats",
            Screen::Settings => "/settings",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Screen::Inbox => "Inbox",
            Screen::Auto => "Auto-approved",
            Screen::Notes => "Notes",
            Screen::Search => "Search",
            Screen::Health => "Health",
            Screen::Stats => "Stats",
            Screen::Settings => "Settings",
        }
    }

    pub fn from_path(path: &str) -> Option<Screen> {
        Self::ALL.into_iter().find(|s| s.path() == path)
    }
}

/// What a page needs to know about the session and the brain.
pub struct Ctx {
    pub csrf: String,
    pub theme: Theme,
    pub owner: bool,
    pub brain: String,
    /// Proposals waiting; `None` when the inbox could not be read.
    pub inbox: Option<usize>,
    /// Auto-approved changes that can still be undone.
    pub auto: Option<usize>,
    pub index: String,
}

/// A short page for a refusal or an error. It shows nothing from the brain.
pub fn message(title: &str, text: &str) -> String {
    page(
        title,
        Theme::System,
        &format!(
            "<main class=\"plain\" id=\"main\">\n<h1>{}</h1>\n<p>{}</p>\n</main>",
            esc(title),
            esc(text)
        ),
    )
}

const LOGO: &str = "<svg class=\"logo\" viewBox=\"0 0 24 24\" width=\"18\" height=\"18\" aria-hidden=\"true\" focusable=\"false\"><path d=\"M5 4h11l3 3v13H5z\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linejoin=\"round\"/><path d=\"M8.5 10h7M8.5 13.5h7M8.5 17h4\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\"/></svg>";

fn count(n: Option<usize>, need: bool) -> String {
    let text = n.map_or("?".to_string(), |n| n.to_string());
    let class = if need && n.is_some_and(|n| n > 0) {
        "n need"
    } else {
        "n"
    };
    format!("<span class=\"{class}\">{text}</span>")
}

fn rail(current: Screen, ctx: &Ctx) -> String {
    let mut nav = String::new();
    for s in Screen::ALL {
        let badge = match s {
            Screen::Inbox => count(ctx.inbox, true),
            Screen::Auto => count(ctx.auto, false),
            _ => String::new(),
        };
        let on = if s == current {
            " on\" aria-current=\"page"
        } else {
            ""
        };
        nav.push_str(&format!(
            "<a class=\"nav{on}\" href=\"{}\"><span>{}</span>{badge}</a>\n",
            s.path(),
            esc(s.title())
        ));
        if s == Screen::Auto {
            nav.push_str("<span class=\"sep\" aria-hidden=\"true\"></span>\n");
        }
    }
    format!(
        "<header class=\"rail\">\n<div class=\"brand\">{LOGO}<span>fbrain</span></div>\n<nav aria-label=\"Main\">\n{nav}</nav>\n<p class=\"foot\">brain: {}<br>{}</p>\n</header>",
        esc(&ctx.brain),
        esc(&ctx.index)
    )
}

pub fn screen(screen: Screen, ctx: &Ctx) -> String {
    let banner = if ctx.owner {
        ""
    } else {
        "<div class=\"banner\" role=\"status\">Read-only: started without your terminal. Approve, edit and settings are off.</div>\n"
    };
    let body = match screen {
        Screen::Settings => settings(ctx),
        Screen::Inbox => waiting(ctx.inbox, "waiting for you"),
        Screen::Auto => waiting(ctx.auto, "auto-approved and still undoable"),
        _ => "<p class=\"soon\">Coming in the next step.</p>".to_string(),
    };
    page(
        screen.title(),
        ctx.theme,
        &format!(
            "<a class=\"skip\" href=\"#main\">Skip to content</a>\n<div class=\"app\">\n{}\n<div class=\"content\">\n{banner}<main id=\"main\" tabindex=\"-1\">\n<h1>{}</h1>\n{body}\n</main>\n</div>\n</div>",
            rail(screen, ctx),
            esc(screen.title())
        ),
    )
}

fn waiting(n: Option<usize>, what: &str) -> String {
    let line = match n {
        Some(n) => format!("<p class=\"sub\">{n} {}</p>\n", esc(what)),
        None => String::new(),
    };
    format!("{line}<p class=\"soon\">Coming in the next step.</p>")
}

fn settings(ctx: &Ctx) -> String {
    let mut out = String::from(
        "<section aria-labelledby=\"theme-h\">\n<h2 id=\"theme-h\">Theme</h2>\n<p class=\"sub\">System follows your operating system's light or dark setting.</p>\n",
    );
    if !ctx.owner {
        out.push_str(&format!(
            "<p>Theme: {}. Read-only: it cannot be changed here.</p>\n</section>",
            ctx.theme.as_str()
        ));
        return out;
    }
    out.push_str(&format!(
        "<form method=\"post\" action=\"/settings/theme\" data-autosubmit>\n<input type=\"hidden\" name=\"csrf\" value=\"{}\">\n<fieldset class=\"choice\">\n<legend class=\"sr\">Theme</legend>\n",
        esc(&ctx.csrf)
    ));
    for t in Theme::ALL {
        let label = match t {
            Theme::System => "System",
            Theme::Light => "Light",
            Theme::Dark => "Dark",
        };
        out.push_str(&format!(
            "<label><input type=\"radio\" name=\"theme\" value=\"{}\"{}> {label}</label>\n",
            t.as_str(),
            if t == ctx.theme { " checked" } else { "" }
        ));
    }
    out.push_str(
        "</fieldset>\n<button class=\"btn primary\" type=\"submit\">Save</button>\n</form>\n</section>",
    );
    out
}
