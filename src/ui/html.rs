//! Server-rendered HTML: one strict escaping helper and the page frame. Every dynamic value
//! goes through `esc`; nothing else may put text into a page.

use super::prefs::Theme;

/// Escapes text for an HTML text node or a quoted attribute value: `& < > " '`. Control
/// characters are made visible first (as everywhere else in fbrain), so a note field cannot
/// smuggle in anything the escaping does not cover.
pub fn esc(s: &str) -> String {
    esc_with(&crate::review::escape(s))
}

/// Like `esc`, but keeps line breaks and tabs: for the text of a `<textarea>` or `<pre>`.
pub fn esc_text(s: &str) -> String {
    esc_with(&crate::review::escape_text(s))
}

fn esc_with(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Percent-encodes `s` for one path segment or one query value: everything but `A-Za-z0-9-._~`.
pub fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The text a percent-encoded path segment stands for; `None` when it is not valid UTF-8.
pub fn dec(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// A whole page. `title` is plain text; `body` is trusted markup built with `esc`. A chosen
/// theme becomes a class on `<html>`; with none, the CSS follows the system setting.
pub fn page(title: &str, theme: Theme, body: &str) -> String {
    page_with(title, theme, "", body)
}

/// `page` with trusted markup (links built with `enc`) added to the `<head>`.
pub fn page_with(title: &str, theme: Theme, head: &str, body: &str) -> String {
    let class = match theme {
        Theme::System => String::new(),
        t => format!(" class=\"theme-{}\"", t.as_str()),
    };
    let title = esc(title);
    format!(
        "<!doctype html>\n<html lang=\"en\"{class}>\n<head>\n<meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
<title>{title} - fbrain</title>\n\
<link rel=\"icon\" href=\"/assets/icon.svg\" type=\"image/svg+xml\">\n\
<link rel=\"stylesheet\" href=\"/assets/app.css\">\n\
<script src=\"/assets/app.js\" defer></script>\n\
{head}</head>\n<body>\n{body}\n</body>\n</html>\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_the_five_characters() {
        assert_eq!(
            esc(r#"<a href="x">'&'</a>"#),
            "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;"
        );
    }

    #[test]
    fn makes_control_characters_visible() {
        assert_eq!(esc("a\u{1b}[31m\nb"), "a\\x1b[31m\\x0ab");
    }

    #[test]
    fn escaped_text_cannot_close_an_attribute() {
        let v = esc("\" onmouseover=\"alert(1)");
        assert!(!v.contains('"'));
    }

    #[test]
    fn text_keeps_its_line_breaks_but_not_its_markup() {
        assert_eq!(esc_text("a<b>\n\tc\u{1b}"), "a&lt;b&gt;\n\tc\\x1b");
    }

    #[test]
    fn path_segments_round_trip() {
        for s in ["a b/c", "projects/é.md", "%41", "x?y=1&z", ""] {
            let e = enc(s);
            assert!(e
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~%".contains(&b)));
            assert_eq!(dec(&e).as_deref(), Some(s));
        }
        assert_eq!(dec("%FF"), None);
        assert_eq!(dec("%4"), None);
        assert_eq!(dec("%zz"), None);
    }

    #[test]
    fn page_titles_are_escaped_and_themes_become_a_class() {
        let p = page("<b>", Theme::Dark, "");
        assert!(p.contains("<title>&lt;b&gt; - fbrain</title>"));
        assert!(p.contains("<html lang=\"en\" class=\"theme-dark\">"));
        assert!(page("x", Theme::System, "").contains("<html lang=\"en\">"));
    }

    // The tokens of the CSS, parsed, so the colours can be checked without a browser.
    const CSS: &str = include_str!("assets/app.css");

    fn block<'a>(start: &str) -> &'a str {
        let from = CSS.find(start).unwrap_or_else(|| panic!("no {start}")) + start.len();
        let len = CSS[from..].find('}').unwrap();
        &CSS[from..from + len]
    }

    fn tokens(block: &str) -> std::collections::HashMap<String, [f64; 3]> {
        block
            .split(';')
            .filter_map(|d| {
                let (k, v) = d.split_once(':')?;
                let hex = v.trim().strip_prefix('#')?;
                if hex.len() != 6 {
                    return None;
                }
                let c = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok().map(f64::from);
                Some((k.trim().to_string(), [c(0)?, c(2)?, c(4)?]))
            })
            .collect()
    }

    fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
        let lum = |c: [f64; 3]| {
            let f = |v: f64| {
                let v = v / 255.0;
                if v <= 0.03928 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
        };
        let (x, y) = (lum(a) + 0.05, lum(b) + 0.05);
        x.max(y) / x.min(y)
    }

    #[test]
    fn dark_tokens_are_the_same_whether_chosen_or_from_the_system() {
        let by_system = tokens(block(":root:not(.theme-light) {"));
        let chosen = tokens(block(":root.theme-dark {"));
        assert!(by_system.len() > 25);
        assert_eq!(by_system, chosen);
    }

    #[test]
    fn text_is_readable_in_both_themes() {
        let pairs = [
            ("--ink", "--bg"),
            ("--muted", "--bg"),
            ("--muted", "--panel"),
            ("--muted", "--hover"),
            ("--need", "--bg"),
            ("--need", "--panel"),
            ("--panel-ink", "--panel"),
            ("--panel-ink", "--nav-on"),
            ("--panel-ink", "--hover"),
            ("--count-ink", "--count-bg"),
            ("--need-ink", "--need"),
            ("--accent-ink", "--accent"),
            ("--ink", "--chip"),
            ("--ink", "--btn-bg"),
            ("--warn", "--bg"),
            ("--crit", "--bg"),
            // The diff: text, gutters and markers on the line colours, words on the stronger ones.
            ("--add-ink", "--add-bg"),
            ("--del-ink", "--del-bg"),
            ("--add-ink", "--add-word"),
            ("--del-ink", "--del-word"),
            ("--muted", "--add-bg"),
            ("--muted", "--del-bg"),
            ("--ok", "--add-bg"),
            ("--crit", "--del-bg"),
            // Kinds, one colour each, wherever they sit.
            ("--op-add", "--bg"),
            ("--op-update", "--bg"),
            ("--op-sup", "--bg"),
            ("--op-inv", "--bg"),
            ("--op-add", "--hover"),
            ("--op-update", "--hover"),
            ("--op-sup", "--hover"),
            ("--op-inv", "--hover"),
            ("--op-add", "--carbon-bg"),
            ("--op-update", "--carbon-bg"),
            ("--op-sup", "--carbon-bg"),
            ("--op-inv", "--carbon-bg"),
            // Warnings, errors, the witness line and the stat in the headings.
            ("--ink", "--bad-bg"),
            ("--warn", "--bad-bg"),
            ("--warn", "--hover"),
            ("--ink", "--del-bg"),
            ("--need", "--decide-bg"),
            ("--muted", "--decide-bg"),
            ("--need", "--sel"),
            ("--ok", "--bg"),
            ("--muted", "--sel"),
            ("--crit", "--hover"),
            // Carbon copies.
            ("--carbon", "--carbon-bg"),
            ("--ink", "--carbon-bg"),
            ("--muted", "--carbon-bg"),
            ("--carbon", "--bg"),
            ("--crit", "--chip"),
            ("--muted", "--bad-bg"),
            ("--op-add", "--bad-bg"),
            ("--op-update", "--bad-bg"),
            ("--op-sup", "--bad-bg"),
            ("--op-inv", "--bad-bg"),
            ("--ok", "--bg"),
            ("--muted", "--sel"),
            ("--op-sup", "--bg"),
            ("--need-ink", "--need"),
            ("--muted", "--panel"),
            ("--warn", "--panel"),
            ("--carbon", "--chip"),
            ("--muted", "--chip"),
        ];
        for (name, t) in [
            ("light", tokens(block(":root {"))),
            ("dark", tokens(block(":root.theme-dark {"))),
        ] {
            for (fg, bg) in pairs {
                let ratio = contrast(t[fg], t[bg]);
                assert!(ratio >= 4.5, "{name}: {fg} on {bg} is {ratio:.2}:1");
            }
        }
    }
}
