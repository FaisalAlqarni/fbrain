//! Replaces known secret and personal-data shapes with `[redacted]`: key prefixes, names that hold
//! a secret (`AWS_SECRET_ACCESS_KEY=...`, `password: ...`, `my password is ...`), bearer tokens,
//! JWTs, passwords in URLs, private key blocks, email addresses and phone numbers. It works by
//! pattern and does not promise to catch everything; automatic approval treats any match as a
//! reason to leave a proposal for the owner.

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
/// A name that contains one of these (case and `-` or `_` aside) holds a secret.
const NAMES: [&str; 7] = [
    "secret",
    "token",
    "password",
    "passwd",
    "api_key",
    "private_key",
    "access_key",
];
const PASSWORD_WORDS: [&str; 3] = ["password", "passwd", "passphrase"];

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn blank(b: &u8) -> bool {
    *b == b' ' || *b == b'\t'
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

fn ident_len(s: &[u8]) -> usize {
    s.iter().take_while(|b| is_word(**b)).count()
}

/// The identifier at the start of `s`, lowercased, with `-` as `_`.
fn folded(ident: &[u8]) -> String {
    ident
        .iter()
        .map(|b| {
            if *b == b'-' {
                '_'
            } else {
                b.to_ascii_lowercase() as char
            }
        })
        .collect()
}

/// `name = value` where the name contains a secret word: the offset where the value starts and
/// its length. A quote may follow the name (`"password": "x"`).
fn assignment(s: &[u8]) -> Option<(usize, usize)> {
    let n = ident_len(s);
    let name = folded(&s[..n]);
    if n == 0 || !NAMES.iter().any(|k| name.contains(k)) {
        return None;
    }
    let mut i = n;
    if matches!(s.get(i), Some(b'"' | b'\'')) {
        i += 1;
    }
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

/// `password is hunter2`: the offset where the word starts and its length.
fn password_is(s: &[u8]) -> Option<(usize, usize)> {
    let n = ident_len(s);
    if !PASSWORD_WORDS.contains(&folded(&s[..n]).as_str()) {
        return None;
    }
    let mut i = n;
    let gap = s[i..].iter().take_while(|b| blank(b)).count();
    i += gap;
    if gap == 0 || !s[i..].get(..2)?.eq_ignore_ascii_case(b"is") {
        return None;
    }
    i += 2;
    let gap = s[i..].iter().take_while(|b| blank(b)).count();
    i += gap;
    let n = s[i..]
        .iter()
        .take_while(|b| !b.is_ascii_whitespace())
        .count();
    (gap > 0 && n > 0).then_some((i, n))
}

/// `Bearer <token>`: the offset of the token and its length (at least 8 characters).
fn bearer(s: &[u8]) -> Option<(usize, usize)> {
    let word = s.get(..6)?;
    if !word.eq_ignore_ascii_case(b"bearer") {
        return None;
    }
    let gap = s[6..].iter().take_while(|b| blank(b)).count();
    let tok = |b: &u8| b.is_ascii_alphanumeric() || b"._~+/=-".contains(b);
    let n = s[6 + gap..].iter().take_while(|b| tok(b)).count();
    (gap > 0 && n >= 8).then_some((6 + gap, n))
}

/// A JSON web token `eyJ<header>.<payload>.<signature>` at the start of `s`.
fn jwt(s: &[u8]) -> Option<usize> {
    if !s.starts_with(b"eyJ") {
        return None;
    }
    let part = |from: usize| s[from..].iter().take_while(|b| is_word(**b)).count();
    let a = part(0);
    if s.get(a) != Some(&b'.') {
        return None;
    }
    let b = part(a + 1);
    if b == 0 || s.get(a + 1 + b) != Some(&b'.') {
        return None;
    }
    Some(a + 1 + b + 1 + part(a + b + 2))
}

/// `://user:pass@`: the offset (from the `:`) where the password starts and its length.
fn url_password(s: &[u8]) -> Option<(usize, usize)> {
    let rest = s.strip_prefix(b"://")?;
    let end = rest
        .iter()
        .position(|b| b.is_ascii_whitespace() || b"/?#@".contains(b))?;
    if rest[end] != b'@' {
        return None;
    }
    let colon = rest[..end].iter().position(|b| *b == b':')?;
    (colon > 0 && colon + 1 < end).then_some((3 + colon + 1, end - colon - 1))
}

fn is_local(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"._%+-".contains(&b)
}

/// An email address at the start of `s`.
fn email(s: &[u8]) -> Option<usize> {
    let local = s.iter().take_while(|b| is_local(**b)).count();
    if local == 0 || s.get(local) != Some(&b'@') {
        return None;
    }
    let dom = &s[local + 1..];
    let n = dom
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric() || **b == b'-' || **b == b'.')
        .count();
    let domain = &dom[..n];
    let domain = &domain[..domain
        .iter()
        .rposition(|b| b.is_ascii_alphanumeric())
        .map_or(0, |p| p + 1)];
    let tld = domain.rsplit(|b| *b == b'.').next().unwrap_or_default();
    let ok = domain.contains(&b'.')
        && !domain.starts_with(b".")
        && tld.len() >= 2
        && tld.iter().all(u8::is_ascii_alphabetic);
    ok.then_some(local + 1 + domain.len())
}

/// A phone number at the start of `s`: `+` and at least 9 digits, with spaces, dashes,
/// parentheses or dots between them; or 9 to 15 digits in groups of at most 4 with a separator
/// (`(555) 123-4567`). Plain digit runs, dates and dotted versions are not phone numbers.
fn phone(s: &[u8]) -> Option<usize> {
    // A date such as 2026-12-15 is not a number to call, whatever follows it.
    let iso = s.len() >= 10
        && s[..10].iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        });
    if iso {
        return None;
    }
    let plus = s.first() == Some(&b'+');
    let mut i = usize::from(plus || s.first() == Some(&b'('));
    let (mut digits, mut group, mut seps, mut run) = (0, 0, 0, 0);
    let (mut small, mut end) = (true, 0);
    while let Some(&c) = s.get(i) {
        if c.is_ascii_digit() {
            digits += 1;
            group += 1;
            small &= group <= 4;
            run = 0;
            end = i + 1;
        } else if matches!(c, b' ' | b'-' | b'(' | b')') || (plus && c == b'.') {
            seps += 1;
            group = 0;
            run += 1;
            if run > 2 {
                break;
            }
        } else {
            break;
        }
        i += 1;
    }
    let shape = if plus {
        digits >= 9
    } else {
        seps >= 1 && small
    };
    (shape && (9..=15).contains(&digits)).then_some(end)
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

/// Text with known secret and personal-data shapes replaced by `[redacted]`.
pub fn redact(text: &str) -> String {
    let text = without_pem(text);
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut kept) = (0, 0);
    // Every cut below sits next to an ASCII byte, so slices stay on char boundaries.
    while i < b.len() {
        let at_start = i == 0 || !is_word(b[i - 1]);
        // (bytes kept before the mask, bytes masked)
        let words = if at_start {
            let local_ok = i == 0 || !is_local(b[i - 1]);
            token_len(&b[i..])
                .map(|n| (0, n))
                .or_else(|| email(&b[i..]).filter(|_| local_ok).map(|n| (0, n)))
                .or_else(|| jwt(&b[i..]).map(|n| (0, n)))
                .or_else(|| bearer(&b[i..]))
                .or_else(|| assignment(&b[i..]))
                .or_else(|| password_is(&b[i..]))
        } else {
            None
        };
        let hit = words
            .or_else(|| {
                let lead = matches!(b[i], b'+' | b'(') || b[i].is_ascii_digit();
                let free = i == 0 || !(is_word(b[i - 1]) || b[i - 1] == b'.');
                if lead && free {
                    phone(&b[i..]).map(|n| (0, n))
                } else {
                    None
                }
            })
            .or_else(|| url_password(&b[i..]));
        match hit {
            Some((skip, n)) => {
                out.push_str(&text[kept..i + skip]);
                out.push_str(MARK);
                i += skip + n;
                kept = i;
            }
            None => i += 1,
        }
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
        let open = "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n";
        assert_eq!(redact(open), "[redacted]");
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

    #[test]
    fn a_name_that_contains_a_secret_word_is_matched() {
        for (t, want) in [
            (
                "AWS_SECRET_ACCESS_KEY=wJalrXUtnFEMI/K7MDENG ok",
                "AWS_SECRET_ACCESS_KEY=[redacted] ok",
            ),
            ("GITHUB_TOKEN = abc", "GITHUB_TOKEN = [redacted]"),
            ("db_passwd:abc", "db_passwd:[redacted]"),
            ("x-api-key: abc", "x-api-key: [redacted]"),
            ("MY_PRIVATE_KEY=abc", "MY_PRIVATE_KEY=[redacted]"),
            ("ACCESS_KEY: abc", "ACCESS_KEY: [redacted]"),
            ("{\"password\": \"abc\"}", "{\"password\": [redacted]"),
        ] {
            assert_eq!(redact(t), want, "{t}");
        }
        // The word alone, or a name without a value, is not a secret.
        for t in ["the token expired", "secret santa", "tokens: none yet"] {
            assert_eq!(redact(t).contains("[redacted]"), t.contains(':'), "{t}");
        }
    }

    #[test]
    fn bearer_tokens_and_jwts_are_replaced() {
        assert_eq!(
            redact("Authorization: Bearer abcdefgh12345678 sent"),
            "Authorization: Bearer [redacted] sent"
        );
        assert_eq!(redact("bearer of bad news"), "bearer of bad news");
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.abc-_";
        assert_eq!(redact(&format!("jwt {jwt}.")), "jwt [redacted].");
        assert_eq!(
            redact("eyJhbGciOiJIUzI1NiJ9 alone"),
            "eyJhbGciOiJIUzI1NiJ9 alone"
        );
    }

    #[test]
    fn a_password_in_a_url_or_after_password_is_replaced() {
        assert_eq!(
            redact("git clone https://bob:s3cret@git.example.com/r.git"),
            "git clone https://bob:[redacted]@git.example.com/r.git"
        );
        assert_eq!(
            redact("see https://example.com/a@b and http://user@host/x"),
            "see https://example.com/a@b and http://user@host/x"
        );
        assert_eq!(
            redact("my password is hunter2, ok"),
            "my password is [redacted] ok"
        );
        assert_eq!(
            redact("The Password IS swordfish"),
            "The Password IS [redacted]"
        );
        assert_eq!(redact("the password is"), "the password is");
    }

    #[test]
    fn email_addresses_are_replaced() {
        assert_eq!(
            redact("write to jane.doe+x@mail.example.com now"),
            "write to [redacted] now"
        );
        for t in ["user@localhost", "a @ b.com", "x@y.z1", "see @mention.here"] {
            assert_eq!(redact(t), t, "{t}");
        }
    }

    #[test]
    fn phone_numbers_are_replaced_and_dates_versions_and_ids_are_not() {
        for t in [
            "+966 50 123 4567",
            "+1-555-123-4567",
            "+966501234567",
            "(555) 123-4567",
            "555-123-4567",
            "+44.20.7946.0958",
        ] {
            assert_eq!(
                redact(&format!("call {t} now")),
                "call [redacted] now",
                "{t}"
            );
        }
        for t in [
            "2026-12-15",
            "2026-12-15 10:24",
            "1.2.3",
            "192.168.1.1",
            "20261215T072054Z-name",
            "12345678",
            "5551234567",
            "ticket 4821",
            "+1234",
        ] {
            assert_eq!(redact(t), t, "{t}");
        }
    }
}
