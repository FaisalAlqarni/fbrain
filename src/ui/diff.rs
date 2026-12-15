//! The diff of a proposal against a note, as the review page draws it: lines with the line
//! numbers of both texts, and inside a changed line the words that changed. Longest common
//! subsequence on lines, then on words; no crate, and bounded so a huge text cannot stall a page.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Same,
    Add,
    Del,
}

/// A piece of a line; `changed` pieces get the stronger background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    pub text: String,
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    /// Line number in the old text (not for an added line).
    pub old: Option<usize>,
    /// Line number in the new text (not for a deleted line).
    pub new: Option<usize>,
    pub text: String,
    /// The line cut into pieces when word-level changes are known; empty otherwise.
    pub segs: Vec<Seg>,
}

/// The most cells of an LCS table that are filled: past this the middle of the text is shown as
/// everything removed, then everything added.
const MAX_CELLS: usize = 6_000_000;

/// Indexes of an LCS of `a` and `b` as `(i, j)` pairs, in order; `None` when the table would be
/// too large.
fn lcs<T: PartialEq>(a: &[T], b: &[T], max_cells: usize) -> Option<Vec<(usize, usize)>> {
    let (n, m) = (a.len(), b.len());
    if n.saturating_mul(m) > max_cells {
        return None;
    }
    let w = m + 1;
    let mut t = vec![0u32; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            t[i * w + j] = if a[i] == b[j] {
                t[(i + 1) * w + j + 1] + 1
            } else {
                t[(i + 1) * w + j].max(t[i * w + j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < n && j < m {
        if a[i] == b[j] {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    Some(out)
}

/// Line diff of `old` to `new`. Within a block of changes every removed line comes before the
/// added ones, and the lines of a removed and an added block that pair up get word-level pieces.
pub fn lines(old: &str, new: &str) -> Vec<Line> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..]
        .iter()
        .rev()
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let pairs = lcs(ma, mb, MAX_CELLS).unwrap_or_default();

    let mut out = Vec::with_capacity(a.len().max(b.len()));
    let same = |out: &mut Vec<Line>, i: usize, j: usize| {
        out.push(Line {
            kind: Kind::Same,
            old: Some(i + 1),
            new: Some(j + 1),
            text: a[i].to_string(),
            segs: Vec::new(),
        });
    };
    for i in 0..pre {
        same(&mut out, i, i);
    }
    let (mut i, mut j) = (pre, pre);
    let end = (a.len() - suf, b.len() - suf);
    let block = |out: &mut Vec<Line>, i: &mut usize, j: &mut usize, to: (usize, usize)| {
        let start = out.len();
        #[allow(clippy::needless_range_loop)] // `k` also numbers the line
        for k in *i..to.0 {
            out.push(Line {
                kind: Kind::Del,
                old: Some(k + 1),
                new: None,
                text: a[k].to_string(),
                segs: Vec::new(),
            });
        }
        let dels = out.len() - start;
        #[allow(clippy::needless_range_loop)] // `k` also numbers the line
        for k in *j..to.1 {
            out.push(Line {
                kind: Kind::Add,
                old: None,
                new: Some(k + 1),
                text: b[k].to_string(),
                segs: Vec::new(),
            });
        }
        pair_words(&mut out[start..], dels);
        (*i, *j) = to;
    };
    for (pi, pj) in pairs {
        block(&mut out, &mut i, &mut j, (pre + pi, pre + pj));
        same(&mut out, i, j);
        i += 1;
        j += 1;
    }
    block(&mut out, &mut i, &mut j, end);
    for k in 0..suf {
        same(&mut out, end.0 + k, end.1 + k);
    }
    out
}

/// In a block of `dels` removed lines followed by added lines, gives the first removed line and
/// the first added line (and so on, in order) their word pieces when they share enough text.
fn pair_words(block: &mut [Line], dels: usize) {
    let adds = block.len() - dels;
    for k in 0..dels.min(adds) {
        let (head, tail) = block.split_at_mut(dels);
        let (d, a) = (&mut head[k], &mut tail[k]);
        if let Some((ds, as_)) = words(&d.text, &a.text) {
            d.segs = ds;
            a.segs = as_;
        }
    }
}

/// Cuts text into words (letters, digits and `_`), runs of white space, and single other
/// characters.
fn tokens(s: &str) -> Vec<&str> {
    #[derive(PartialEq, Clone, Copy)]
    enum C {
        Word,
        Space,
        Other,
    }
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            C::Word
        } else if c.is_whitespace() {
            C::Space
        } else {
            C::Other
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev: Option<C> = None;
    for (i, c) in s.char_indices() {
        let k = class(c);
        if prev.is_some_and(|p| p != k || k == C::Other) {
            out.push(&s[start..i]);
            start = i;
        }
        prev = Some(k);
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// The word-level pieces of a removed line and the added line that replaces it; `None` when they
/// have too little in common for highlighting to help (the whole line is then simply changed), or
/// are too long to compare.
pub fn words(old: &str, new: &str) -> Option<(Vec<Seg>, Vec<Seg>)> {
    let (a, b) = (tokens(old), tokens(new));
    if a.len() > 1500 || b.len() > 1500 {
        return None;
    }
    let pairs = lcs(&a, &b, 1_000_000)?;
    let kept: usize = pairs
        .iter()
        .filter(|(i, _)| !a[*i].trim().is_empty())
        .map(|(i, _)| a[*i].chars().count())
        .sum();
    let total = |t: &[&str]| {
        t.iter()
            .filter(|x| !x.trim().is_empty())
            .map(|x| x.chars().count())
            .sum::<usize>()
    };
    // Less than a third in common: the highlight would colour nearly everything.
    if kept * 3 < total(&a).max(total(&b)) {
        return None;
    }
    let build = |toks: &[&str], keep: Vec<usize>| {
        let mut segs: Vec<Seg> = Vec::new();
        let mut k = 0;
        for (i, t) in toks.iter().enumerate() {
            let same = keep.get(k) == Some(&i);
            if same {
                k += 1;
            }
            match segs.last_mut() {
                Some(s) if s.changed == !same => s.text.push_str(t),
                _ => segs.push(Seg {
                    text: (*t).to_string(),
                    changed: !same,
                }),
            }
        }
        segs
    };
    let left = build(&a, pairs.iter().map(|p| p.0).collect());
    let right = build(&b, pairs.iter().map(|p| p.1).collect());
    Some((left, right))
}

/// One row of the drawn diff.
pub enum Row<'a> {
    Line(&'a Line),
    /// This many unchanged lines are left out.
    Gap(usize),
}

/// The lines to draw: each change with `context` unchanged lines around it, and a gap row where
/// longer stretches of unchanged lines are left out.
pub fn rows(lines: &[Line], context: usize) -> Vec<Row<'_>> {
    let mut show = vec![false; lines.len()];
    for (i, l) in lines.iter().enumerate() {
        if l.kind != Kind::Same {
            let from = i.saturating_sub(context);
            let to = (i + context + 1).min(lines.len());
            show[from..to].iter_mut().for_each(|s| *s = true);
        }
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if show[i] {
            out.push(Row::Line(&lines[i]));
            i += 1;
        } else {
            let run = show[i..].iter().take_while(|s| !**s).count();
            // A gap row that hides one line is no shorter than the line.
            if run == 1 {
                out.push(Row::Line(&lines[i]));
            } else {
                out.push(Row::Gap(run));
            }
            i += run;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(l: &[Line]) -> String {
        l.iter()
            .map(|l| match l.kind {
                Kind::Same => ' ',
                Kind::Add => '+',
                Kind::Del => '-',
            })
            .collect()
    }

    fn text(segs: &[Seg], changed: bool) -> Vec<&str> {
        segs.iter()
            .filter(|s| s.changed == changed)
            .map(|s| s.text.as_str())
            .collect()
    }

    #[test]
    fn identical_texts_have_no_changes() {
        let l = lines("a\nb\n", "a\nb\n");
        assert_eq!(kinds(&l), "  ");
        assert_eq!((l[1].old, l[1].new), (Some(2), Some(2)));
        assert!(lines("", "").is_empty());
    }

    #[test]
    fn an_added_note_is_all_additions_with_new_line_numbers() {
        let l = lines("", "one\ntwo\n");
        assert_eq!(kinds(&l), "++");
        assert_eq!((l[0].old, l[0].new), (None, Some(1)));
        assert_eq!((l[1].old, l[1].new), (None, Some(2)));
    }

    #[test]
    fn a_changed_line_is_removed_then_added_with_both_numbers() {
        let l = lines("a\nb\nc\n", "a\nB\nc\nd\n");
        assert_eq!(kinds(&l), " -+ +");
        assert_eq!((l[1].old, l[1].new), (Some(2), None));
        assert_eq!((l[2].old, l[2].new), (None, Some(2)));
        assert_eq!((l[3].old, l[3].new), (Some(3), Some(3)));
        assert_eq!((l[4].old, l[4].new), (None, Some(4)));
    }

    #[test]
    fn removed_lines_come_before_added_ones_in_a_block() {
        let l = lines("x\ny\n", "p\nq\nr\n");
        assert_eq!(kinds(&l), "--+++");
    }

    #[test]
    fn a_move_is_a_removal_and_an_addition() {
        let l = lines("a\nb\nc\n", "b\nc\na\n");
        assert_eq!(kinds(&l).matches('-').count(), 1);
        assert_eq!(kinds(&l).matches('+').count(), 1);
    }

    #[test]
    fn crlf_and_a_missing_final_newline_do_not_show_as_changes() {
        assert_eq!(kinds(&lines("a\r\nb\r\n", "a\nb")), "  ");
    }

    #[test]
    fn words_that_changed_are_marked_and_the_rest_is_not() {
        let l = lines(
            "Orders ship on Monday.\n",
            "Orders ship on Tuesday, by post.\n",
        );
        assert_eq!(kinds(&l), "-+");
        assert_eq!(text(&l[0].segs, true), ["Monday"]);
        assert_eq!(text(&l[1].segs, true), ["Tuesday, by post"]);
        assert_eq!(text(&l[0].segs, false), ["Orders ship on ", "."]);
        // The pieces put the line back together.
        for line in &l {
            let whole: String = line.segs.iter().map(|s| s.text.as_str()).collect();
            assert_eq!(whole, line.text);
        }
    }

    #[test]
    fn lines_with_little_in_common_are_not_highlighted_word_by_word() {
        let l = lines("alpha beta gamma\n", "one two three four\n");
        assert_eq!(kinds(&l), "-+");
        assert!(l[0].segs.is_empty() && l[1].segs.is_empty());
        assert!(words("", "x").is_none());
    }

    #[test]
    fn punctuation_and_spacing_changes_are_found() {
        let (a, b) = words("run(a, b)", "run(a,  b, c)").unwrap();
        assert_eq!(text(&a, true), [" "]);
        assert_eq!(text(&b, true), ["  ", ", c"]);
    }

    #[test]
    fn unicode_words_are_whole_words() {
        let (a, b) = words("héllo wörld", "héllo wörlds").unwrap();
        assert_eq!(text(&a, true), ["wörld"]);
        assert_eq!(text(&b, true), ["wörlds"]);
    }

    #[test]
    fn the_diff_always_rebuilds_both_texts() {
        // A small generator, so the shapes are varied without a dependency.
        let mut seed = 12345u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for _ in 0..200 {
            let mk = |next: &mut dyn FnMut(u64) -> u64| {
                (0..next(12))
                    .map(|_| format!("line {}", next(5)))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let (old, new) = (mk(&mut next), mk(&mut next));
            let l = lines(&old, &new);
            let side = |keep: Kind| {
                l.iter()
                    .filter(|x| x.kind == Kind::Same || x.kind == keep)
                    .map(|x| x.text.as_str())
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                side(Kind::Del),
                old.lines().collect::<Vec<_>>(),
                "{old:?} {new:?}"
            );
            assert_eq!(
                side(Kind::Add),
                new.lines().collect::<Vec<_>>(),
                "{old:?} {new:?}"
            );
            // Numbers count up on each side.
            let olds: Vec<usize> = l.iter().filter_map(|x| x.old).collect();
            let news: Vec<usize> = l.iter().filter_map(|x| x.new).collect();
            assert!(olds.iter().copied().eq(1..=olds.len()));
            assert!(news.iter().copied().eq(1..=news.len()));
        }
    }

    #[test]
    fn a_huge_text_is_not_compared_line_by_line_but_is_still_shown() {
        let old: String = (0..4000).map(|i| format!("old {i}\n")).collect();
        let new: String = (0..4000).map(|i| format!("new {i}\n")).collect();
        let l = lines(&old, &new);
        assert_eq!(l.len(), 8000);
        assert_eq!(kinds(&l).matches('-').count(), 4000);
        let long = "word ".repeat(2000);
        assert!(words(&long, &format!("{long}x")).is_none());
    }

    #[test]
    fn long_unchanged_stretches_are_folded_to_a_gap() {
        let old: String = (0..30).map(|i| format!("l{i}\n")).collect();
        let new = old.replace("l15\n", "changed\n");
        let l = lines(&old, &new);
        let r = rows(&l, 3);
        let gaps: Vec<usize> = r
            .iter()
            .filter_map(|x| if let Row::Gap(n) = x { Some(*n) } else { None })
            .collect();
        assert_eq!(gaps, [12, 11]);
        // 3 lines before, the change, 3 after, and the two gaps.
        assert_eq!(r.len(), 3 + 2 + 3 + 2);
        // A single unchanged line is shown, not folded.
        let l = lines("a\nb\nc\nd\ne\nf\ng\nh\n", "X\nb\nc\nd\ne\nf\ng\nY\n");
        assert!(rows(&l, 3).iter().all(|x| matches!(x, Row::Line(_))));
    }
}
