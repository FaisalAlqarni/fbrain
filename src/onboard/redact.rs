//! Replaces known secret shapes with `[redacted]`. It works by pattern and does not promise
//! to catch every secret.

const MARK: &str = "[redacted]";
const PREFIXES: [&str; 8] = [
    "sk-ant-",
    "sk-",
    "ghp_",
    "gho_",
    "github_pat_",
    "xoxa-",
    "xoxb-",
    "xoxp-",
];
const NAMES: [&str; 4] = ["password", "secret", "token", "api_key"];

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// The length of a token at the start of `s`, if one starts there.
fn token_len(s: &[u8]) -> Option<usize> {
    for p in PREFIXES {
        if let Some(rest) = s.strip_prefix(p.as_bytes()) {
            let n = rest.iter().take_while(|b| is_word(**b)).count();
            if n >= 16 {
                return Some(p.len() + n);
            }
        }
    }
    let rest = s.strip_prefix(b"AKIA")?;
    let key = |b: &u8| b.is_ascii_uppercase() || b.is_ascii_digit();
    (rest.len() >= 16 && rest[..16].iter().all(key) && !rest.get(16).is_some_and(key)).then_some(20)
}

/// The length of `name = value` up to the start of the value, and the value's length.
fn assignment(s: &[u8]) -> Option<(usize, usize)> {
    let name = NAMES
        .iter()
        .find(|n| s.len() >= n.len() && s[..n.len()].eq_ignore_ascii_case(n.as_bytes()))?;
    let blank = |b: &u8| *b == b' ' || *b == b'\t';
    let mut i = name.len();
    i += s[i..].iter().take_while(|b| blank(b)).count();
    if !matches!(s.get(i), Some(b'=' | b':')) {
        return None;
    }
    i += 1;
    i += s[i..].iter().take_while(|b| blank(b)).count();
    let n = s[i..]
        .iter()
        .take_while(|b| !b.is_ascii_whitespace())
        .count();
    (n > 0).then_some((i, n))
}

/// Drops private key blocks, line by line.
fn without_pem(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_block = false;
    for line in text.split_inclusive('\n') {
        if in_block {
            if line.contains("-----END") {
                in_block = false;
                if line.ends_with('\n') {
                    out.push('\n');
                }
            }
        } else if line.contains("-----BEGIN") && line.contains("PRIVATE KEY-----") {
            out.push_str(MARK);
            in_block = !line.contains("-----END");
            if !in_block && line.ends_with('\n') {
                out.push('\n');
            }
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Text with known secret shapes replaced by `[redacted]`.
pub fn redact(text: &str) -> String {
    let text = without_pem(text);
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut kept) = (0, 0);
    // Every cut below sits next to an ASCII byte, so slices stay on char boundaries.
    while i < b.len() {
        let at_start = i == 0 || !is_word(b[i - 1]);
        if at_start {
            if let Some(n) = token_len(&b[i..]) {
                out.push_str(&text[kept..i]);
                out.push_str(MARK);
                i += n;
                kept = i;
                continue;
            }
        }
        if let Some((skip, n)) = assignment(&b[i..]) {
            out.push_str(&text[kept..i + skip]);
            out.push_str(MARK);
            i += skip + n;
            kept = i;
            continue;
        }
        i += 1;
    }
    out.push_str(&text[kept..]);
    out
}

#[cfg(test)]
mod tests {
    use super::redact;

    fn r20() -> String {
        "a".repeat(20)
    }

    #[test]
    fn an_anthropic_style_key_is_replaced() {
        let t = format!("key {}{} here", "sk-ant-", r20());
        assert_eq!(redact(&t), "key [redacted] here");
    }

    #[test]
    fn a_github_token_is_replaced() {
        assert_eq!(redact(&format!("{}{}", "ghp_", r20())), "[redacted]");
    }

    #[test]
    fn an_aws_key_id_is_replaced() {
        assert_eq!(redact(&format!("AKIA{}", "A".repeat(16))), "[redacted]");
    }

    #[test]
    fn a_password_assignment_keeps_its_name_and_separator() {
        assert_eq!(redact("password=hunter2 ok"), "password=[redacted] ok");
    }

    #[test]
    fn an_api_key_assignment_is_matched_in_any_case_with_spaces() {
        assert_eq!(redact("API_KEY: abc def"), "API_KEY: [redacted] def");
    }

    #[test]
    fn a_private_key_block_is_replaced_as_a_whole() {
        let pem = format!(
            "-----BEGIN {}\nMIIEvQIBADANBg\n-----END {}",
            "RSA PRIVATE KEY-----", "RSA PRIVATE KEY-----"
        );
        assert_eq!(redact(&pem), "[redacted]");
    }

    #[test]
    fn a_short_sk_word_is_left_alone() {
        assert_eq!(redact("sk-short"), "sk-short");
    }

    #[test]
    fn a_prefix_inside_a_word_is_left_alone() {
        let t = "task-01-source-list-over-mcp-and-more";
        assert_eq!(redact(t), t);
    }

    #[test]
    fn the_other_named_prefixes_are_replaced() {
        for p in ["sk-", "gho_", "github_pat_", "xoxa-", "xoxb-", "xoxp-"] {
            let t = format!("see {p}{} end", r20());
            assert_eq!(redact(&t), "see [redacted] end", "{p}");
        }
    }

    #[test]
    fn secret_and_token_assignments_are_replaced() {
        assert_eq!(redact("secret=abc1 x"), "secret=[redacted] x");
        assert_eq!(redact("token: abc2 x"), "token: [redacted] x");
    }
}
