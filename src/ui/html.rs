//! Server-rendered HTML: one strict escaping helper and the page frame. Every dynamic value
//! goes through `esc`; nothing else may put text into a page.

/// Escapes text for an HTML text node or a quoted attribute value: `& < > " '`. Control
/// characters are made visible first (as everywhere else in fbrain), so a note field cannot
/// smuggle in anything the escaping does not cover.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in crate::review::escape(s).chars() {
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

/// A whole page. `title` and `body` are trusted markup built with `esc`.
pub fn page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
<title>{title} - fbrain</title>\n\
<link rel=\"icon\" href=\"/assets/icon.svg\" type=\"image/svg+xml\">\n\
<link rel=\"stylesheet\" href=\"/assets/app.css\">\n\
<script src=\"/assets/app.js\" defer></script>\n\
</head>\n<body>\n{body}\n</body>\n</html>\n"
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
}
