//! A small, safe markdown renderer for notes: headings, paragraphs, lists, quotes, code blocks and
//! rules, and inline code, emphasis and links. Nothing is passed through: every character of the
//! note is escaped, raw HTML is shown as text, and a link is made only for `http(s)` addresses and
//! for notes of this brain. Everything else becomes plain text.

use super::html::{enc, esc, esc_text};

/// How links in the text are made.
pub struct Links<'a> {
    /// The note being drawn, for relative links.
    pub from: &'a str,
    /// The note a `[[wiki link]]` names, if any.
    pub wiki: &'a dyn Fn(&str) -> Option<String>,
    /// Whether this brain has a note at this path.
    pub exists: &'a dyn Fn(&str) -> bool,
}

/// The address of a note's page.
pub fn note_href(rel: &str) -> String {
    let path: Vec<String> = rel.split('/').map(enc).collect();
    format!("/notes/{}", path.join("/"))
}

pub fn render(md: &str, links: &Links) -> String {
    let lines: Vec<&str> = md.lines().collect();
    blocks(&lines, links, false)
}

fn indent_of(l: &str) -> usize {
    l.len() - l.trim_start_matches(' ').len()
}

fn fence_of(l: &str) -> Option<(char, usize)> {
    let t = l.trim_start_matches(' ');
    if indent_of(l) > 3 {
        return None;
    }
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3).then_some((c, n))
}

fn heading_of(l: &str) -> Option<(usize, &str)> {
    if indent_of(l) > 3 {
        return None;
    }
    let t = l.trim_start_matches(' ');
    let n = t.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&n) {
        return None;
    }
    let rest = &t[n..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    Some((n, rest.trim().trim_end_matches('#').trim_end()))
}

fn is_rule(l: &str) -> bool {
    let t = l.trim();
    let mut cs = t.chars().filter(|c| !c.is_whitespace());
    let Some(first) = cs.next().filter(|c| matches!(c, '-' | '*' | '_')) else {
        return false;
    };
    t.chars().filter(|c| !c.is_whitespace()).count() >= 3
        && t.chars().all(|c| c == first || c.is_whitespace())
}

/// `(ordered, content offset)` of a list item line.
fn item_of(l: &str) -> Option<(bool, usize)> {
    let ind = indent_of(l);
    if ind > 3 {
        return None;
    }
    let t = &l[ind..];
    let b = t.as_bytes();
    if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        return Some((false, ind + 2));
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits)
        && b.len() > digits + 1
        && matches!(b[digits], b'.' | b')')
        && b[digits + 1] == b' '
    {
        return Some((true, ind + digits + 2));
    }
    None
}

fn starts_block(l: &str) -> bool {
    fence_of(l).is_some()
        || heading_of(l).is_some()
        || is_rule(l)
        || item_of(l).is_some()
        || l.trim_start().starts_with('>')
}

/// `tight` leaves paragraphs unwrapped (the content of a list item without blank lines).
fn blocks(lines: &[&str], links: &Links, tight: bool) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if l.trim().is_empty() {
            i += 1;
        } else if let Some((c, n)) = fence_of(l) {
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() {
                let t = lines[i].trim();
                if t.chars().all(|x| x == c) && t.chars().count() >= n {
                    i += 1;
                    break;
                }
                code.push(lines[i]);
                i += 1;
            }
            out.push_str(&format!(
                "<pre><code>{}</code></pre>\n",
                esc_text(&code.join("\n"))
            ));
        } else if let Some((n, text)) = heading_of(l) {
            // The page's own title is the h1: a note's `#` is a second-level heading.
            let h = (n + 1).min(6);
            out.push_str(&format!("<h{h}>{}</h{h}>\n", inline(text, links, true)));
            i += 1;
        } else if is_rule(l) {
            out.push_str("<hr>\n");
            i += 1;
        } else if l.trim_start().starts_with('>') {
            let mut inner = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let t = lines[i].trim_start().trim_start_matches('>');
                inner.push(t.strip_prefix(' ').unwrap_or(t));
                i += 1;
            }
            out.push_str(&format!(
                "<blockquote>\n{}</blockquote>\n",
                blocks(&inner, links, false)
            ));
        } else if let Some((ordered, _)) = item_of(l) {
            let (html, next) = list(lines, i, ordered, links);
            out.push_str(&html);
            i = next;
        } else {
            let mut para = vec![l.trim()];
            i += 1;
            while i < lines.len() && !lines[i].trim().is_empty() && !starts_block(lines[i]) {
                para.push(lines[i].trim());
                i += 1;
            }
            let text = inline(&para.join(" "), links, true);
            if tight {
                out.push_str(&text);
                out.push('\n');
            } else {
                out.push_str(&format!("<p>{text}</p>\n"));
            }
        }
    }
    out
}

/// A list starting at `lines[start]`; the html and the index after it.
fn list(lines: &[&str], start: usize, ordered: bool, links: &Links) -> (String, usize) {
    let mut items: Vec<Vec<String>> = Vec::new();
    let mut loose = false;
    let mut i = start;
    while i < lines.len() {
        let l = lines[i];
        if let Some((o, off)) = item_of(l).filter(|_| i == start || indent_of(l) < 2) {
            if o != ordered {
                break;
            }
            items.push(vec![l[off.min(l.len())..].to_string()]);
            i += 1;
        } else if l.trim().is_empty() {
            // A blank line continues the list only when an indented line follows.
            let next = lines[i + 1..].iter().find(|x| !x.trim().is_empty());
            match next {
                Some(n) if indent_of(n) >= 2 || item_of(n).is_some_and(|(o, _)| o == ordered) => {
                    loose = true;
                    if let Some(last) = items.last_mut() {
                        last.push(String::new());
                    }
                    i += 1;
                }
                _ => break,
            }
        } else if indent_of(l) >= 2 && !items.is_empty() {
            let cut = l.len() - l.trim_start_matches(' ').len();
            items
                .last_mut()
                .expect("a list has an item")
                .push(l[cut.min(2)..].to_string());
            i += 1;
        } else if !starts_block(l) && !items.is_empty() {
            // A lazy continuation of the item's paragraph.
            items
                .last_mut()
                .expect("a list has an item")
                .push(l.trim().to_string());
            i += 1;
        } else {
            break;
        }
    }
    let tag = if ordered { "ol" } else { "ul" };
    let mut out = format!("<{tag}>\n");
    for item in &items {
        let body: Vec<&str> = item.iter().map(String::as_str).collect();
        out.push_str(&format!(
            "<li>{}</li>\n",
            blocks(&body, links, !loose).trim_end()
        ));
    }
    out.push_str(&format!("</{tag}>\n"));
    (out, i)
}

/// The address a markdown link may point to, or `None` when it must be plain text.
enum Target {
    External(String),
    Note(String),
}

fn target_of(url: &str, links: &Links) -> Option<Target> {
    let url = url.trim();
    if url.is_empty() || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let parsed = url::Url::parse(url).ok()?;
        parsed.host_str()?;
        return Some(Target::External(url.to_string()));
    }
    // Any other scheme (`javascript:`, `data:`, `mailto:`...), or a network-path reference.
    let head = url.split(['/', '?', '#']).next().unwrap_or("");
    if head.contains(':') || url.starts_with("//") || url.starts_with('#') || url.starts_with('\\')
    {
        return None;
    }
    let path = url.split(['?', '#']).next().unwrap_or("");
    if !path.to_ascii_lowercase().ends_with(".md") {
        return None;
    }
    let dir = links.from.rsplit_once('/').map_or("", |(d, _)| d);
    let joined = if path.starts_with('/') {
        path.trim_start_matches('/').to_string()
    } else if dir.is_empty() {
        path.to_string()
    } else {
        format!("{dir}/{path}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for p in joined.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    let rel = parts.join("/");
    (links.exists)(&rel).then_some(Target::Note(rel))
}

/// Inline markup. `allow_links` is false inside a link's own text.
fn inline(s: &str, links: &Links, allow_links: bool) -> String {
    let mut out = String::new();
    let mut lit = String::new();
    let flush = |out: &mut String, lit: &mut String| {
        if !lit.is_empty() {
            out.push_str(&esc(lit));
            lit.clear();
        }
    };
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        let c = rest.chars().next().expect("not at the end");
        let step = c.len_utf8();
        match c {
            '\\' => {
                if let Some(n) = rest[1..].chars().next().filter(char::is_ascii_punctuation) {
                    lit.push(n);
                    i += 1 + n.len_utf8();
                    continue;
                }
            }
            '`' => {
                let n = rest.chars().take_while(|x| *x == '`').count();
                let ticks = "`".repeat(n);
                if let Some(end) = rest[n..].find(&ticks) {
                    // The closing run must be exactly as long.
                    let close = n + end;
                    if !rest[close + n..].starts_with('`') {
                        let code = &rest[n..close];
                        let code = code
                            .strip_prefix(' ')
                            .and_then(|c| c.strip_suffix(' '))
                            .unwrap_or(code);
                        flush(&mut out, &mut lit);
                        out.push_str(&format!("<code>{}</code>", esc(code)));
                        i += close + n;
                        continue;
                    }
                }
                lit.push_str(&ticks);
                i += n;
                continue;
            }
            '[' if allow_links => {
                if let Some((html, used)) = bracket(rest, links) {
                    flush(&mut out, &mut lit);
                    out.push_str(&html);
                    i += used;
                    continue;
                }
            }
            '!' if allow_links && rest.starts_with("![[") => {
                if let Some((html, used)) = bracket(&rest[1..], links) {
                    flush(&mut out, &mut lit);
                    out.push_str(&html);
                    i += 1 + used;
                    continue;
                }
            }
            '*' | '_' => {
                let n = rest.chars().take_while(|x| *x == c).count();
                if (1..=2).contains(&n) {
                    let before = s[..i].chars().next_back();
                    let word_edge = c == '_' && before.is_some_and(char::is_alphanumeric);
                    let delim = c.to_string().repeat(n);
                    let inner_from = &rest[n..];
                    if !word_edge
                        && inner_from
                            .chars()
                            .next()
                            .is_some_and(|x| !x.is_whitespace())
                    {
                        if let Some(end) = find_close(inner_from, &delim, c) {
                            let inner = &inner_from[..end];
                            flush(&mut out, &mut lit);
                            let tag = if n == 2 { "strong" } else { "em" };
                            out.push_str(&format!(
                                "<{tag}>{}</{tag}>",
                                inline(inner, links, allow_links)
                            ));
                            i += n + end + n;
                            continue;
                        }
                    }
                }
                lit.push_str(&c.to_string().repeat(n));
                i += n;
                continue;
            }
            _ => {}
        }
        lit.push(c);
        i += step;
    }
    flush(&mut out, &mut lit);
    out
}

/// The offset of the closing `delim` in `s`: not after a space, and for `_` not inside a word.
fn find_close(s: &str, delim: &str, c: char) -> Option<usize> {
    let mut from = 0;
    while let Some(p) = s[from..].find(delim) {
        let at = from + p;
        let prev = s[..at].chars().next_back();
        let next = s[at + delim.len()..].chars().next();
        let ok = prev.is_some_and(|x| !x.is_whitespace())
            && !(c == '_' && next.is_some_and(char::is_alphanumeric))
            && at > 0
            && !s[at + delim.len()..].starts_with(c);
        if ok {
            return Some(at);
        }
        from = at + delim.len();
    }
    None
}

/// `[[wiki]]`, `[text](url)` at the start of `s`: the html and the bytes used.
fn bracket(s: &str, links: &Links) -> Option<(String, usize)> {
    if let Some(inner) = s.strip_prefix("[[") {
        let end = inner.find("]]")?;
        let body = &inner[..end];
        if body.is_empty() || body.contains(['\n', '[']) {
            return None;
        }
        let (target, shown) = body.split_once('|').unwrap_or((body, body));
        let name = target.split(['#', '^']).next().unwrap_or("").trim();
        let used = 2 + end + 2;
        return Some(match (links.wiki)(name) {
            Some(rel) => (
                format!("<a href=\"{}\">{}</a>", note_href(&rel), esc(shown.trim())),
                used,
            ),
            None => (
                format!("<span class=\"missing\">{}</span>", esc(shown.trim())),
                used,
            ),
        });
    }
    // The matching `]`, allowing nested brackets.
    let mut depth = 0;
    let mut close = None;
    for (j, ch) in s.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(j);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let after = &s[close + 1..];
    let url_part = after.strip_prefix('(')?;
    let mut depth = 1;
    let mut end = None;
    for (j, ch) in url_part.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(j);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let used = close + 1 + 1 + end + 1;
    let text = &s[1..close];
    // `(url "title")`: the title is dropped.
    let url = url_part[..end].split(' ').next().unwrap_or("");
    let shown = inline(text, links, false);
    let html = match target_of(url, links) {
        Some(Target::External(u)) => format!(
            "<a href=\"{}\" rel=\"noopener noreferrer nofollow\">{shown}</a>",
            esc(&u)
        ),
        Some(Target::Note(rel)) => format!("<a href=\"{}\">{shown}</a>", note_href(&rel)),
        None => shown,
    };
    Some((html, used))
}

/// `body` without its first line when that line is `# <title>`: the page already shows the title.
pub fn drop_leading_title(body: &str, title: &str) -> String {
    let lines: Vec<&str> = body.lines().collect();
    let Some(first) = lines.iter().position(|l| !l.trim().is_empty()) else {
        return body.to_string();
    };
    match heading_of(lines[first]) {
        Some((1, text)) if text.trim().to_lowercase() == title.trim().to_lowercase() => {
            let rest = &lines[first + 1..];
            let skip = rest.iter().take_while(|l| l.trim().is_empty()).count();
            rest[skip..].join("\n")
        }
        _ => body.to_string(),
    }
}

/// A search snippet as plain text: without the title it starts with, without heading marks, and
/// with `[[note]]` and `[text](url)` shown as their text.
pub fn plain_snippet(snippet: &str, title: &str) -> String {
    let mut t = snippet.trim();
    let title = title.trim();
    if !title.is_empty() {
        t = t.strip_prefix(title).map_or(t, str::trim_start);
        if let Some(r) = t.strip_prefix("# ").and_then(|r| r.strip_prefix(title)) {
            t = r.trim_start();
        }
    }
    let words: Vec<&str> = t
        .split_whitespace()
        .filter(|w| !(w.len() <= 6 && w.chars().all(|c| c == '#')))
        .collect();
    strip_markup(&words.join(" "))
}

fn strip_markup(s: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if let Some(inner) = rest.strip_prefix("[[") {
            if let Some(end) = inner.find("]]") {
                let body = &inner[..end];
                out.push_str(body.rsplit('|').next().unwrap_or(body));
                i += 2 + end + 2;
                continue;
            }
        }
        if rest.starts_with('[') {
            if let Some(close) = rest.find("](") {
                if let Some(end) = rest[close + 2..].find(')') {
                    out.push_str(&rest[1..close]);
                    i += close + 2 + end + 1;
                    continue;
                }
            }
        }
        let c = rest.chars().next().expect("not at the end");
        if c != '`' && !rest.starts_with("**") {
            out.push(c);
            i += c.len_utf8();
        } else {
            i += if c == '`' { 1 } else { 2 };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(md: &str) -> String {
        let wiki = |t: &str| (t == "Other").then(|| "folder/Other.md".to_string());
        let exists = |p: &str| p == "folder/Other.md" || p == "a/b.md" || p == "top.md";
        render(
            md,
            &Links {
                from: "a/c.md",
                wiki: &wiki,
                exists: &exists,
            },
        )
    }

    #[test]
    fn headings_paragraphs_and_rules() {
        assert_eq!(
            r("# Title\n\ntext\nmore\n\n---\n"),
            "<h2>Title</h2>\n<p>text more</p>\n<hr>\n"
        );
        assert_eq!(
            r("###### six\n####### seven"),
            "<h6>six</h6>\n<p>####### seven</p>\n"
        );
        assert_eq!(r("#nospace"), "<p>#nospace</p>\n");
    }

    #[test]
    fn lists_nest_and_numbers() {
        assert_eq!(r("- a\n- b\n"), "<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n");
        assert_eq!(r("1. a\n2. b\n"), "<ol>\n<li>a</li>\n<li>b</li>\n</ol>\n");
        let n = r("- a\n  - b\n  - c\n- d\n");
        assert!(
            n.contains("<li>a\n<ul>\n<li>b</li>\n<li>c</li>\n</ul></li>"),
            "{n}"
        );
        assert!(n.ends_with("<li>d</li>\n</ul>\n"), "{n}");
        // A list ends at a paragraph that is not indented after a blank line.
        assert_eq!(r("- a\n\ntext"), "<ul>\n<li>a</li>\n</ul>\n<p>text</p>\n");
    }

    #[test]
    fn code_blocks_keep_everything_literal() {
        let h = r("```rust\nlet a = \"<b>\" && *x*;\n```\nafter");
        assert_eq!(
            h,
            "<pre><code>let a = &quot;&lt;b&gt;&quot; &amp;&amp; *x*;</code></pre>\n<p>after</p>\n"
        );
        // An unclosed fence runs to the end.
        assert!(r("```\n# not a heading").contains("<pre><code># not a heading</code></pre>"));
        assert_eq!(r("a `x < y` b"), "<p>a <code>x &lt; y</code> b</p>\n");
        assert_eq!(r("`` a`b ``"), "<p><code>a`b</code></p>\n");
    }

    #[test]
    fn emphasis_and_quotes() {
        assert_eq!(
            r("**bold** and *it* and _it_"),
            "<p><strong>bold</strong> and <em>it</em> and <em>it</em></p>\n"
        );
        assert_eq!(r("2 * 3 * 4"), "<p>2 * 3 * 4</p>\n");
        assert_eq!(r("snake_case_name"), "<p>snake_case_name</p>\n");
        assert_eq!(r("\\*not\\*"), "<p>*not*</p>\n");
        assert_eq!(r("**open"), "<p>**open</p>\n");
        assert_eq!(
            r("> quoted\n> more"),
            "<blockquote>\n<p>quoted more</p>\n</blockquote>\n"
        );
    }

    #[test]
    fn raw_html_is_text() {
        let h = r("<script>alert(1)</script>\n\n<img src=x onerror=alert(1)> **<b>x</b>**\n\n- <iframe src=x>");
        assert!(
            !h.contains("<script")
                && !h.contains("<img")
                && !h.contains("<iframe")
                && !h.contains("<b>"),
            "{h}"
        );
        assert!(h.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{h}");
        assert!(h.contains("<strong>&lt;b&gt;x&lt;/b&gt;</strong>"), "{h}");
        // Control characters are made visible.
        assert!(r("a\u{1b}[31mb").contains("\\x1b"));
    }

    #[test]
    fn only_http_and_note_links_become_links() {
        let h = r("[ok](https://example.com/a?b=1&c=\"2\") [js](javascript:alert(1)) [JS](JaVaScRiPt:alert(1)) [d](data:text/html,x) [m](mailto:a@b.c) [f](file:///etc/passwd) [n](//evil.example/x) [a](#frag)");
        assert!(h.contains("<a href=\"https://example.com/a?b=1&amp;c=&quot;2&quot;\" rel=\"noopener noreferrer nofollow\">ok</a>"), "{h}");
        assert_eq!(h.matches("<a ").count(), 1, "{h}");
        assert!(h.contains(">ok</a> js JS d m f n a</p>"), "{h}");
        assert!(!h.contains("javascript") && !h.contains("data:text"), "{h}");
        // A scheme hidden with a tab, a space or an entity is not a link either.
        let h = r("[x](java\tscript:alert(1)) [y](&#106;avascript:alert(1))  [z](http://)");
        assert!(!h.contains("<a "), "{h}");
    }

    #[test]
    fn relative_note_links_and_wiki_links_stay_in_the_brain() {
        let h = r("[b](b.md) [t](../top.md#x) [o](../folder/Other.md) [gone](nothere.md) [up](../../../etc/x.md) [[Other]] [[Other|shown]] [[Missing]] ![[Other]]");
        assert!(h.contains("<a href=\"/notes/a/b.md\">b</a>"), "{h}");
        assert!(h.contains("<a href=\"/notes/top.md\">t</a>"), "{h}");
        assert!(
            h.contains("<a href=\"/notes/folder/Other.md\">o</a>"),
            "{h}"
        );
        assert!(
            h.contains("<a href=\"/notes/folder/Other.md\">Other</a>"),
            "{h}"
        );
        assert!(
            h.contains("<a href=\"/notes/folder/Other.md\">shown</a>"),
            "{h}"
        );
        assert!(h.contains("<span class=\"missing\">Missing</span>"), "{h}");
        assert!(!h.contains("nothere.md\""), "{h}");
        assert!(!h.contains("etc/x.md\""), "{h}");
    }

    #[test]
    fn a_link_text_cannot_hold_another_link_or_break_the_attribute() {
        let h = r("[[inner](https://a.example)](https://b.example) [x](https://a.example/\"onmouseover=\"alert(1))");
        assert_eq!(h.matches("<a ").count(), 2, "{h}");
        assert!(!h.contains("\"onmouseover"), "{h}");
        let h = r("[unclosed](https://a.example");
        assert!(!h.contains("<a "), "{h}");
    }

    #[test]
    fn odd_input_does_not_panic() {
        for s in [
            "",
            "[",
            "]]",
            "[[",
            "[[]]",
            "![[",
            "`",
            "``",
            "*",
            "**",
            "_",
            "[a](",
            "[a]()",
            "- ",
            "1.",
            "> ",
            "\\",
            "é*é*é",
            "[é](é.md)",
            "- a\n\n\n\n  b",
            "```",
            "~~~\n~~~",
            "  - x",
            "     code",
        ] {
            let _ = r(s);
        }
    }

    #[test]
    fn the_title_line_is_dropped_only_when_it_is_the_title() {
        assert_eq!(
            drop_leading_title("# Shop notes\n\nText\n", "Shop notes"),
            "Text"
        );
        assert_eq!(
            drop_leading_title("\n# shop NOTES\nText", "Shop notes"),
            "Text"
        );
        assert_eq!(
            drop_leading_title("# Other\n\nText\n", "Shop notes"),
            "# Other\n\nText\n"
        );
        assert_eq!(
            drop_leading_title("Text\n# Shop notes\n", "Shop notes"),
            "Text\n# Shop notes\n"
        );
        assert_eq!(
            drop_leading_title("## Shop notes\nText", "Shop notes"),
            "## Shop notes\nText"
        );
        assert_eq!(drop_leading_title("", "x"), "");
    }

    #[test]
    fn a_snippet_loses_its_title_heading_marks_and_link_syntax() {
        assert_eq!(
            plain_snippet(
                "Rate limiter # Rate limiter Token bucket per key.",
                "Rate limiter"
            ),
            "Token bucket per key."
        );
        assert_eq!(
            plain_snippet(
                "Working style # Working style ## Reviews - Prefer a summary.",
                "Working style"
            ),
            "Reviews - Prefer a summary."
        );
        assert_eq!(
            plain_snippet("See [[notes/a|the note]] and [[b]] and [docs](https://x.example/a) and **bold** `code`.", "T"),
            "See the note and b and docs and bold code."
        );
        assert_eq!(plain_snippet("# Alone", "Other"), "Alone");
        assert_eq!(plain_snippet("", "T"), "");
        assert_eq!(plain_snippet("[broken](", "T"), "[broken](");
    }
}
