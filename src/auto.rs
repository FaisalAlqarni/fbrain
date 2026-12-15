//! Automatic approval: the narrow proposals fbrain may approve itself when the owner opted in
//! with `[auto_approve]`. `check` is a pure function of the proposal and what is known about the
//! brain. Every rule fails toward the inbox: a doubt, an error or a missing fact is `Manual`.

use crate::config::AutoApprove;
use crate::note::{split_frontmatter, Note};
use crate::onboard::redact;
use crate::proposals::{Conflict, Op, ProposalInput};

/// What `check` decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Every rule passed; `rules` names them in the order they were checked.
    Auto { rules: Vec<&'static str> },
    /// The owner decides; `reason` says why, in a line that is safe to show an agent.
    Manual { reason: String },
}

/// What the rules look at, gathered by the caller.
pub struct Facts<'a> {
    pub input: &'a ProposalInput,
    /// The similar notes `propose` listed, with their scores.
    pub conflicts: &'a [Conflict],
    /// The scores come from the embedding model; false when it was not available.
    pub scored: bool,
    /// A private note is similar to the proposal (the proposal file does not list it).
    pub private_similar: bool,
    /// The target, a superseded note or a listed similar note is protected.
    pub protected: bool,
    /// The target note as it is now, if the file exists.
    pub target: Option<&'a Note>,
}

fn manual(reason: impl Into<String>) -> Verdict {
    Verdict::Manual {
        reason: reason.into(),
    }
}

/// Whether `pattern` matches the `/`-separated note path `path`: `*` matches any run of
/// characters inside one folder or file name, a whole-name `**` matches any number of folders
/// (also none). Case is significant.
pub(crate) fn glob_match(pattern: &str, path: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').collect();
    let s: Vec<&str> = path.split('/').collect();
    segments(&p, &s)
}

fn segments(p: &[&str], s: &[&str]) -> bool {
    match p.split_first() {
        None => s.is_empty(),
        Some((&"**", rest)) => (0..=s.len()).any(|skip| segments(rest, &s[skip..])),
        Some((first, rest)) => match s.split_first() {
            Some((name, tail)) => name_match(first, name) && segments(rest, tail),
            None => false,
        },
    }
}

/// `*` matches any run of characters within one name.
fn name_match(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if pi < p.len() && p[pi] == n[ni] {
            pi += 1;
            ni += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// A note path component compared the way a case-insensitive file system would.
fn is(name: &str, want: &str) -> bool {
    name.eq_ignore_ascii_case(want)
}

/// The proposed body when it only appends to `current`: every line of `current` is kept, in
/// order, and something follows. Only a difference in trailing newlines is ignored. Both texts
/// use LF endings.
fn appended<'a>(current: &str, proposed: &'a str) -> Option<&'a str> {
    let cur = current.trim_end_matches('\n');
    let rest = proposed.strip_prefix(cur)?;
    // The old last line must end where it ended: no characters added to it.
    let tail = if cur.is_empty() {
        rest
    } else {
        rest.strip_prefix('\n')
            .or_else(|| rest.is_empty().then_some(rest))?
    };
    (!tail.trim().is_empty()).then_some(tail)
}

/// Decides whether `input` may be approved without the owner. See the module doc.
pub fn check(cfg: &AutoApprove, f: &Facts) -> Verdict {
    let input = f.input;
    let mut rules: Vec<&'static str> = Vec::new();

    // 1. enabled.
    if !cfg.enabled {
        return manual("automatic approval is off");
    }
    rules.push("enabled");

    // 8. Always manual, whatever the config says.
    if matches!(input.op, Op::Invalidate | Op::Supersede) {
        return manual("invalidate and supersede always need your review");
    }
    let parts: Vec<&str> = input.target.split('/').collect();
    let dirs = &parts[..parts.len().saturating_sub(1)];
    if is(&input.target, "ME.md")
        || parts
            .first()
            .is_some_and(|d| is(d, "me") && parts.len() > 1)
    {
        return manual("ME.md and me/ always need your review");
    }
    if dirs.iter().any(|d| is(d, "decisions")) {
        return manual("decisions/ always needs your review");
    }
    if input.extra.iter().any(|(k, _)| k == "private") {
        return manual("a proposal that sets private always needs your review");
    }
    if f.target.is_some_and(Note::is_private) {
        return manual("private notes always need your review");
    }
    if !input.extra.is_empty() {
        return manual("the proposal sets fields beyond its body");
    }
    let body = input.body.strip_prefix('\u{feff}').unwrap_or(&input.body);
    if split_frontmatter(body).0.is_some() {
        return manual("the body starts with a frontmatter block");
    }
    if f.protected || f.target.is_some_and(Note::is_protected) {
        return manual("it touches a protected note");
    }
    if f.private_similar {
        return manual("a similar note needs your review");
    }
    rules.push("safe-target");

    // 1. op.
    if !cfg.ops.contains(&input.op) {
        return manual(format!("{} is not in ops", op_word(input.op)));
    }
    rules.push("op");

    // 2. path.
    if !cfg.paths.iter().any(|g| glob_match(g, &input.target)) {
        return manual("the target is not in paths");
    }
    rules.push("path");

    // 3. update only appends to a work log.
    let body = body.replace("\r\n", "\n");
    match (input.op, f.target) {
        (Op::Add, None) => {}
        (Op::Add, Some(_)) => return manual("the target already exists"),
        (Op::Update, None) => return manual("the target note is missing"),
        (Op::Update, Some(note)) => {
            if !dirs.iter().any(|d| is(d, "work-log")) {
                return manual("an update is only approved for notes in a work-log folder");
            }
            if appended(&note.body, &body).is_none() {
                return manual("the update changes existing lines instead of appending");
            }
            rules.push("append-only");
        }
        _ => unreachable!("invalidate and supersede returned above"),
    }

    // 4. size.
    if input.body.len() > cfg.max_bytes {
        return manual(format!(
            "the body is {} bytes, over max_bytes {}",
            input.body.len(),
            cfg.max_bytes
        ));
    }
    rules.push("size");

    // 5. source.
    if input.source.trim().is_empty() {
        return manual("the proposal has no source");
    }
    rules.push("source");

    // 6. similar notes.
    if !f.scored {
        return manual("similarity scores are not available (no model)");
    }
    if let Some(top) = f
        .conflicts
        .iter()
        .map(|c| c.score)
        .max_by(|a, b| a.total_cmp(b))
    {
        // A score that is not a number never passes.
        if top.is_nan() || top > cfg.max_conflict_score {
            return manual(format!(
                "a similar note scores {top:.2}, over max_conflict_score {:.2}",
                cfg.max_conflict_score
            ));
        }
    }
    rules.push("similarity");

    // 7. secrets and personal data.
    if [&input.body, &input.rationale, &input.source]
        .iter()
        .any(|t| redact(t) != **t)
    {
        return manual("it looks like it holds a secret or personal data");
    }
    rules.push("no-secrets");

    Verdict::Auto { rules }
}

fn op_word(op: Op) -> &'static str {
    match op {
        Op::Add => "add",
        Op::Update => "update",
        Op::Supersede => "supersede",
        Op::Invalidate => "invalidate",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ModelCheck;

    fn cfg() -> AutoApprove {
        AutoApprove {
            enabled: true,
            ..AutoApprove::default()
        }
    }

    fn input(op: Op, target: &str, body: &str) -> ProposalInput {
        ProposalInput {
            op,
            target: target.into(),
            supersedes: None,
            body: body.into(),
            proposed_by: "codex".into(),
            source: "session 4".into(),
            rationale: "worth keeping".into(),
            extra: Vec::new(),
        }
    }

    fn note(rel: &str, text: &str) -> Note {
        Note::parse(rel, text)
    }

    fn facts<'a>(input: &'a ProposalInput, target: Option<&'a Note>) -> Facts<'a> {
        Facts {
            input,
            conflicts: &[],
            scored: true,
            private_similar: false,
            protected: false,
            target,
        }
    }

    fn reason(v: Verdict) -> String {
        match v {
            Verdict::Manual { reason } => reason,
            Verdict::Auto { rules } => panic!("expected manual, got auto {rules:?}"),
        }
    }

    fn conflict(score: f32) -> Conflict {
        Conflict {
            rel_path: "projects/a/other.md".into(),
            score,
            protected: false,
        }
    }

    const LOG: &str = "projects/a/work-log/2026-12.md";

    #[test]
    fn glob_star_stays_in_one_name_and_double_star_crosses_folders() {
        assert!(glob_match("projects/*/work-log/**", LOG));
        assert!(glob_match(
            "projects/*/work-log/**",
            "projects/a/work-log/x/y.md"
        ));
        assert!(!glob_match(
            "projects/*/work-log/**",
            "projects/a/b/work-log/x.md"
        ));
        assert!(!glob_match(
            "projects/*/work-log/**",
            "projects/a/lessons/x.md"
        ));
        assert!(glob_match("projects/**/x.md", "projects/x.md"));
        assert!(glob_match("projects/**/x.md", "projects/a/b/x.md"));
        assert!(glob_match("a/*.md", "a/b.md"));
        assert!(!glob_match("a/*.md", "a/b/c.md"));
        assert!(glob_match("a/b*d*f.md", "a/bcdef.md"));
        assert!(!glob_match("a/b*d*f.md", "a/bcdeg.md"));
        assert!(glob_match("*", "x"));
        assert!(!glob_match("*", "x/y"));
        assert!(!glob_match("a/b.md", "a/B.md"));
        assert!(!glob_match("a/b", "a/b/c"));
    }

    #[test]
    fn a_new_work_log_note_passes_every_rule_and_names_them() {
        let i = input(Op::Add, LOG, "# Log\n\nDid a thing.\n");
        let v = check(&cfg(), &facts(&i, None));
        assert_eq!(
            v,
            Verdict::Auto {
                rules: vec![
                    "enabled",
                    "safe-target",
                    "op",
                    "path",
                    "size",
                    "source",
                    "similarity",
                    "no-secrets"
                ]
            }
        );
    }

    #[test]
    fn rule_1_off_or_an_op_outside_ops_is_manual() {
        let i = input(Op::Add, LOG, "x\n");
        let off = AutoApprove::default();
        assert_eq!(
            reason(check(&off, &facts(&i, None))),
            "automatic approval is off"
        );
        let only_update = AutoApprove {
            ops: vec![Op::Update],
            ..cfg()
        };
        assert_eq!(
            reason(check(&only_update, &facts(&i, None))),
            "add is not in ops"
        );
    }

    #[test]
    fn rule_2_a_target_outside_paths_is_manual() {
        let i = input(Op::Add, "projects/a/notes.md", "x\n");
        assert_eq!(
            reason(check(&cfg(), &facts(&i, None))),
            "the target is not in paths"
        );
        let lessons = input(Op::Add, "projects/a/lessons/one.md", "x\n");
        assert!(matches!(
            check(&cfg(), &facts(&lessons, None)),
            Verdict::Auto { .. }
        ));
    }

    #[test]
    fn rule_3_an_update_may_only_append_to_a_work_log() {
        let old = note(LOG, "# Log\n\n- one\n- two\n");
        let ok = input(Op::Update, LOG, "# Log\n\n- one\n- two\n- three\n");
        match check(&cfg(), &facts(&ok, Some(&old))) {
            Verdict::Auto { rules } => assert!(rules.contains(&"append-only")),
            v => panic!("{v:?}"),
        }
        // A trailing newline difference alone is ignored on either side.
        let no_nl = input(Op::Update, LOG, "# Log\n\n- one\n- two\n- three");
        assert!(matches!(
            check(&cfg(), &facts(&no_nl, Some(&old))),
            Verdict::Auto { .. }
        ));
        let old_no_nl = note(LOG, "# Log\n\n- one\n- two");
        assert!(matches!(
            check(&cfg(), &facts(&ok, Some(&old_no_nl))),
            Verdict::Auto { .. }
        ));
        for (why, body) in [
            ("an edited line", "# Log\n\n- one\n- 2\n- three\n"),
            ("a removed line", "# Log\n\n- one\n- three\n"),
            (
                "text added to the last line",
                "# Log\n\n- one\n- two!\n- x\n",
            ),
            ("a line inserted before", "# Log\n\n- zero\n- one\n- two\n"),
            ("nothing appended", "# Log\n\n- one\n- two\n"),
            ("only blank lines appended", "# Log\n\n- one\n- two\n\n\n"),
        ] {
            let i = input(Op::Update, LOG, body);
            assert_eq!(
                reason(check(&cfg(), &facts(&i, Some(&old)))),
                "the update changes existing lines instead of appending",
                "{why}"
            );
        }
        // The last old line may not grow into a longer line.
        let i = input(Op::Update, LOG, "# Log\n\n- one\n- twofold\n");
        assert!(matches!(
            check(&cfg(), &facts(&i, Some(&old))),
            Verdict::Manual { .. }
        ));
    }

    #[test]
    fn rule_3_an_update_outside_a_work_log_is_manual_even_when_it_appends() {
        let path = "projects/a/lessons/one.md";
        let old = note(path, "- one\n");
        let i = input(Op::Update, path, "- one\n- two\n");
        assert_eq!(
            reason(check(&cfg(), &facts(&i, Some(&old)))),
            "an update is only approved for notes in a work-log folder"
        );
    }

    #[test]
    fn rule_3_crlf_in_the_proposal_is_read_as_lf() {
        let old = note(LOG, "- one\n");
        let i = input(Op::Update, LOG, "- one\r\n- two\r\n");
        assert!(matches!(
            check(&cfg(), &facts(&i, Some(&old))),
            Verdict::Auto { .. }
        ));
    }

    #[test]
    fn rule_3_an_add_over_an_existing_note_is_manual() {
        let old = note(LOG, "- one\n");
        let i = input(Op::Add, LOG, "- one\n- two\n");
        assert_eq!(
            reason(check(&cfg(), &facts(&i, Some(&old)))),
            "the target already exists"
        );
    }

    #[test]
    fn rule_4_a_body_over_max_bytes_is_manual_and_exactly_max_passes() {
        let small = AutoApprove {
            max_bytes: 10,
            ..cfg()
        };
        let at = input(Op::Add, LOG, "0123456789");
        assert!(matches!(
            check(&small, &facts(&at, None)),
            Verdict::Auto { .. }
        ));
        let over = input(Op::Add, LOG, "01234567890");
        assert_eq!(
            reason(check(&small, &facts(&over, None))),
            "the body is 11 bytes, over max_bytes 10"
        );
    }

    #[test]
    fn rule_5_a_missing_or_blank_source_is_manual() {
        for s in ["", "  \n"] {
            let mut i = input(Op::Add, LOG, "x\n");
            i.source = s.into();
            assert_eq!(
                reason(check(&cfg(), &facts(&i, None))),
                "the proposal has no source"
            );
        }
    }

    #[test]
    fn rule_6_similar_notes_over_the_score_or_without_scores_are_manual() {
        let i = input(Op::Add, LOG, "x\n");
        let at = [conflict(0.75), conflict(0.6)];
        let mut f = facts(&i, None);
        f.conflicts = &at;
        assert!(matches!(check(&cfg(), &f), Verdict::Auto { .. }));
        let over = [conflict(0.6), conflict(0.76)];
        f.conflicts = &over;
        assert_eq!(
            reason(check(&cfg(), &f)),
            "a similar note scores 0.76, over max_conflict_score 0.75"
        );
        let nan = [conflict(f32::NAN)];
        f.conflicts = &nan;
        assert!(matches!(check(&cfg(), &f), Verdict::Manual { .. }));
        let mut unscored = facts(&i, None);
        unscored.scored = false;
        assert_eq!(
            reason(check(&cfg(), &unscored)),
            "similarity scores are not available (no model)"
        );
    }

    #[test]
    fn rule_7_secrets_in_the_body_rationale_or_source_are_manual() {
        let key = format!("sk-ant-{}", "a".repeat(20));
        let mut i = input(Op::Add, LOG, &format!("the key is {key}\n"));
        let why = "it looks like it holds a secret or personal data";
        assert_eq!(reason(check(&cfg(), &facts(&i, None))), why);
        i.body = "fine\n".into();
        i.rationale = "password: hunter2".into();
        assert_eq!(reason(check(&cfg(), &facts(&i, None))), why);
        i.rationale = "fine".into();
        i.source = format!("see {key}");
        assert_eq!(reason(check(&cfg(), &facts(&i, None))), why);
    }

    #[test]
    fn rule_8_me_and_decisions_and_invalidate_supersede_are_manual_even_when_listed() {
        let wide = AutoApprove {
            paths: vec!["**".into()],
            ops: vec![Op::Add, Op::Update, Op::Invalidate, Op::Supersede],
            ..cfg()
        };
        for target in ["ME.md", "me/working-style.md", "Me/x.md", "me.MD"] {
            let i = input(Op::Add, target, "x\n");
            assert_eq!(
                reason(check(&wide, &facts(&i, None))),
                "ME.md and me/ always need your review",
                "{target}"
            );
        }
        for target in [
            "decisions/x.md",
            "projects/a/decisions/0001.md",
            "projects/a/Decisions/x.md",
        ] {
            let i = input(Op::Add, target, "x\n");
            assert_eq!(
                reason(check(&wide, &facts(&i, None))),
                "decisions/ always needs your review",
                "{target}"
            );
        }
        for op in [Op::Invalidate, Op::Supersede] {
            let i = input(op, LOG, "x\n");
            assert_eq!(
                reason(check(&wide, &facts(&i, None))),
                "invalidate and supersede always need your review"
            );
        }
        // A folder that merely contains the word is not the folder.
        let i = input(Op::Add, "projects/a/work-log/me-and-decisions.md", "x\n");
        assert!(matches!(
            check(&wide, &facts(&i, None)),
            Verdict::Auto { .. }
        ));
    }

    #[test]
    fn rule_8_private_in_any_form_is_manual() {
        let wide = AutoApprove {
            paths: vec!["**".into()],
            ..cfg()
        };
        let private = note(LOG, "---\nprivate: true\n---\n- one\n");
        let i = input(Op::Update, LOG, "- one\n- two\n");
        assert_eq!(
            reason(check(&wide, &facts(&i, Some(&private)))),
            "private notes always need your review"
        );
        // A note whose frontmatter does not parse counts as private.
        let broken = note(LOG, "---\nprivate: [\n---\n- one\n");
        assert_eq!(
            reason(check(&wide, &facts(&i, Some(&broken)))),
            "private notes always need your review"
        );
        // A proposal that sets private, as a field or in a body frontmatter block.
        let mut set = input(Op::Add, LOG, "x\n");
        set.extra = vec![("private".into(), crate::note::FmValue::Bool(false))];
        assert_eq!(
            reason(check(&wide, &facts(&set, None))),
            "a proposal that sets private always needs your review"
        );
        let fm = input(Op::Add, LOG, "---\nprivate: true\n---\nx\n");
        assert_eq!(
            reason(check(&wide, &facts(&fm, None))),
            "the body starts with a frontmatter block"
        );
        let bom = input(Op::Add, LOG, "\u{feff}---\nprivate: true\n---\nx\n");
        assert_eq!(
            reason(check(&wide, &facts(&bom, None))),
            "the body starts with a frontmatter block"
        );
        // A similar private note blocks, and the reason does not say it is private.
        let plain = input(Op::Add, LOG, "x\n");
        let mut f = facts(&plain, None);
        f.private_similar = true;
        let r = reason(check(&wide, &f));
        assert_eq!(r, "a similar note needs your review");
        assert!(!r.contains("private"));
    }

    #[test]
    fn rule_8_protected_and_extra_fields_are_manual() {
        let wide = AutoApprove {
            paths: vec!["**".into()],
            ..cfg()
        };
        let protected = note(LOG, "---\nprotected: true\n---\n- one\n");
        let i = input(Op::Update, LOG, "- one\n- two\n");
        assert_eq!(
            reason(check(&wide, &facts(&i, Some(&protected)))),
            "it touches a protected note"
        );
        let plain = input(Op::Add, LOG, "x\n");
        let mut f = facts(&plain, None);
        f.protected = true;
        assert_eq!(reason(check(&wide, &f)), "it touches a protected note");
        for key in ["map_repo", "set_status", "projects"] {
            let mut i = input(Op::Add, LOG, "x\n");
            i.extra = vec![(key.into(), crate::note::FmValue::Str("v".into()))];
            assert_eq!(
                reason(check(&wide, &facts(&i, None))),
                "the proposal sets fields beyond its body",
                "{key}"
            );
        }
    }

    #[test]
    fn model_check_setting_does_not_change_the_rules() {
        let off = AutoApprove {
            model_check: ModelCheck::Off,
            ..cfg()
        };
        let i = input(Op::Add, LOG, "x\n");
        assert_eq!(
            check(&off, &facts(&i, None)),
            check(&cfg(), &facts(&i, None))
        );
    }
}
