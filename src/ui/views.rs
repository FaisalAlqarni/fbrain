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

/// A short page for a refusal or an error.
pub fn message(title: &str, text: &str) -> String {
    page(
        title,
        &format!("<main><h1>{}</h1>\n<p>{}</p></main>", esc(title), esc(text)),
    )
}

pub fn screen(screen: Screen, csrf: &str, theme: Theme, owner: bool) -> String {
    let body = if screen == Screen::Settings {
        settings(csrf, theme, owner)
    } else {
        "<p>Coming in the next step.</p>".to_string()
    };
    page(
        screen.title(),
        &format!("<main><h1>{}</h1>\n{body}</main>", esc(screen.title())),
    )
}

fn settings(csrf: &str, theme: Theme, owner: bool) -> String {
    if !owner {
        return "<p>Read-only: settings are off.</p>".to_string();
    }
    let mut out = format!(
        "<form method=\"post\" action=\"/settings/theme\">\n<input type=\"hidden\" name=\"csrf\" value=\"{}\">\n",
        esc(csrf)
    );
    for t in Theme::ALL {
        out.push_str(&format!(
            "<label><input type=\"radio\" name=\"theme\" value=\"{0}\"{1}> {0}</label>\n",
            t.as_str(),
            if t == theme { " checked" } else { "" }
        ));
    }
    out.push_str("<button type=\"submit\">Save</button>\n</form>");
    out
}
