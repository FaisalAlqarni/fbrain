//! The pages. Every dynamic value goes through `html::esc`.

use super::html::{esc, page, page_with};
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
    pub theme: Theme,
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

/// The screens that have no data of their own yet.
pub fn screen(screen: Screen, ctx: &Ctx) -> String {
    let body = match screen {
        Screen::Settings => theme_section(ctx),
        _ => "<p class=\"soon\">Coming in the next step.</p>".to_string(),
    };
    let body = format!("{}{body}", heading(screen.title()));
    frame(screen, screen.title(), ctx, "", "", &body)
}

/// A page inside the rail: `body` is trusted markup, `main_class` sizes the working area
/// (`wide` for lists and reviews) and `head` adds trusted markup to the page head. The heading
/// is part of `body`.
pub fn frame(
    current: Screen,
    title: &str,
    ctx: &Ctx,
    main_class: &str,
    head: &str,
    body: &str,
) -> String {
    let class = if main_class.is_empty() {
        String::new()
    } else {
        format!(" class=\"{main_class}\"")
    };
    page_with(
        title,
        ctx.theme,
        head,
        &format!(
            "<a class=\"skip\" href=\"#main\">Skip to content</a>\n<div class=\"app\">\n{}\n<div class=\"content\">\n<main id=\"main\" tabindex=\"-1\"{class}>\n{body}\n</main>\n</div>\n</div>",
            rail(current, ctx),
        ),
    )
}

/// A `<h1>` with the given text.
pub fn heading(text: &str) -> String {
    format!("<h1>{}</h1>\n", esc(text))
}

pub fn theme_section(ctx: &Ctx) -> String {
    let mut out = String::from(
        "<section aria-labelledby=\"theme-h\">\n<h2 id=\"theme-h\">Theme</h2>\n<p class=\"sub\">System follows your operating system's light or dark setting.</p>\n",
    );
    out.push_str(
        "<form method=\"post\" action=\"/settings/theme\" data-autosubmit>\n<fieldset class=\"choice\">\n<legend class=\"sr\">Theme</legend>\n",
    );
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
