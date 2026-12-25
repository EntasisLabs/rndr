//! Line diffs for `Diff`: Myers' algorithm on the lines between a common
//! start and end, grouped into runs of changes with context around them.

/// What happened to one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Same,
    Removed,
    Added,
}

/// One row of the diff as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub text: String,
    /// `None` for a run's heading.
    pub op: Option<Op>,
    /// Its number in the old text, from 1.
    pub old: Option<u32>,
    /// Its number in the new text, from 1.
    pub new: Option<u32>,
    /// Which run of changes it belongs to.
    pub hunk: u64,
}

/// Past this many differences, the rest of the middle is shown as removed
/// then added, rather than searched: the search's memory grows with the
/// square of it.
const MOST_EDITS: usize = 1024;

/// The edit script that turns `a` into `b`, one op per line.
pub(crate) fn ops(a: &[&str], b: &[&str]) -> Vec<Op> {
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let end = a[start..]
        .iter()
        .rev()
        .zip(b[start..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let mut out = vec![Op::Same; start];
    out.extend(middle(&a[start..a.len() - end], &b[start..b.len() - end]));
    out.extend(std::iter::repeat_n(Op::Same, end));
    out
}

/// Myers' greedy search, keeping each round's furthest points to walk back.
fn middle(a: &[&str], b: &[&str]) -> Vec<Op> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let fallback = || {
        let mut out = vec![Op::Removed; a.len()];
        out.extend(std::iter::repeat_n(Op::Added, b.len()));
        out
    };
    if n == 0 || m == 0 {
        return fallback();
    }
    // `trace[d][k + d]` is the furthest x on diagonal k after d edits.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = None;
    'search: for d in 0..=((n + m) as usize).min(MOST_EDITS) as isize {
        let last = trace.last();
        let at = |k: isize| last.map_or(0, |v: &Vec<isize>| v[(k + d - 1) as usize]);
        let mut round = vec![0isize; (2 * d + 1) as usize];
        for k in (-d..=d).step_by(2) {
            let down = k == -d || (k != d && at(k - 1) < at(k + 1));
            let mut x = if d == 0 {
                0
            } else if down {
                at(k + 1)
            } else {
                at(k - 1) + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            round[(k + d) as usize] = x;
            if x >= n && y >= m {
                trace.push(round);
                found = Some(d);
                break 'search;
            }
        }
        trace.push(round);
    }
    let Some(edits) = found else {
        return fallback();
    };
    // Walk back from the end: each round is one edit, then the run of
    // equal lines that followed it.
    let mut out = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (1..=edits).rev() {
        let prev = &trace[(d - 1) as usize];
        let at = |k: isize| prev[(k + d - 1) as usize];
        let k = x - y;
        let down = k == -d || (k != d && at(k - 1) < at(k + 1));
        let prev_k = if down { k + 1 } else { k - 1 };
        let (prev_x, prev_y) = (at(prev_k), at(prev_k) - prev_k);
        let (mid_x, mid_y) = if down {
            (prev_x, prev_y + 1)
        } else {
            (prev_x + 1, prev_y)
        };
        while x > mid_x && y > mid_y {
            out.push(Op::Same);
            x -= 1;
            y -= 1;
        }
        out.push(if down { Op::Added } else { Op::Removed });
        (x, y) = (prev_x, prev_y);
    }
    while x > 0 && y > 0 {
        out.push(Op::Same);
        x -= 1;
        y -= 1;
    }
    out.reverse();
    out
}

/// The rows to draw: each run of changes with `context` unchanged lines on
/// either side, under a heading. Runs closer than twice that share one.
pub(crate) fn lines(before: &str, after: &str, context: usize) -> Vec<Line> {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let script = ops(&a, &b);
    // Each op with the line it is about, and its numbers.
    let mut rows = Vec::with_capacity(script.len());
    let (mut i, mut j) = (0usize, 0usize);
    for op in script {
        let row = match op {
            Op::Same => (op, a[i], Some(i), Some(j)),
            Op::Removed => (op, a[i], Some(i), None),
            Op::Added => (op, b[j], None, Some(j)),
        };
        i += usize::from(op != Op::Added);
        j += usize::from(op != Op::Removed);
        rows.push(row);
    }
    let changed: Vec<usize> = (0..rows.len()).filter(|&r| rows[r].0 != Op::Same).collect();
    let mut out = Vec::new();
    let mut hunk = 0u64;
    let mut at = 0;
    while at < changed.len() {
        // Gather changes whose context would touch.
        let first = changed[at];
        let mut last = first;
        while at + 1 < changed.len() && changed[at + 1] - last <= 2 * context + 1 {
            at += 1;
            last = changed[at];
        }
        at += 1;
        let from = first.saturating_sub(context);
        let to = (last + context + 1).min(rows.len());
        let span = &rows[from..to];
        let old_len = span.iter().filter(|r| r.0 != Op::Added).count();
        let new_len = span.iter().filter(|r| r.0 != Op::Removed).count();
        // Where the run starts in each text, from 1; an empty side names
        // the line before it, as unified diffs do.
        let old_start = i_before(&rows, from, true) + usize::from(old_len > 0);
        let new_start = i_before(&rows, from, false) + usize::from(new_len > 0);
        hunk += 1;
        out.push(Line {
            text: format!("@@ -{old_start},{old_len} +{new_start},{new_len} @@"),
            op: None,
            old: None,
            new: None,
            hunk,
        });
        for &(op, text, old, new) in span {
            out.push(Line {
                text: text.to_string(),
                op: Some(op),
                old: old.map(|n| n as u32 + 1),
                new: new.map(|n| n as u32 + 1),
                hunk,
            });
        }
    }
    out
}

/// How many lines of one side come before row `from`.
fn i_before(rows: &[(Op, &str, Option<usize>, Option<usize>)], from: usize, old: bool) -> usize {
    rows[..from]
        .iter()
        .filter(|r| {
            if old {
                r.0 != Op::Added
            } else {
                r.0 != Op::Removed
            }
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(a: &[&str], b: &[&str], script: &[Op]) -> Vec<String> {
        let (mut i, mut j) = (0, 0);
        let mut out = Vec::new();
        for op in script {
            match op {
                Op::Same => {
                    assert_eq!(a[i], b[j], "a same line is the same");
                    out.push(a[i].to_string());
                    i += 1;
                    j += 1;
                }
                Op::Removed => i += 1,
                Op::Added => {
                    out.push(b[j].to_string());
                    j += 1;
                }
            }
        }
        assert_eq!((i, j), (a.len(), b.len()), "the script covers both texts");
        out
    }

    #[test]
    fn scripts_turn_one_text_into_the_other_with_fewest_edits() {
        let cases: &[(&str, &str, usize)] = &[
            ("a b c a b b a", "c b a b a c", 5),
            ("", "x y", 2),
            ("x y", "", 2),
            ("same", "same", 0),
            ("a b c d e", "a x c d y", 4),
        ];
        for (before, after, edits) in cases {
            let a: Vec<&str> = before.split_whitespace().collect();
            let b: Vec<&str> = after.split_whitespace().collect();
            let script = ops(&a, &b);
            assert_eq!(apply(&a, &b, &script), b, "{before} -> {after}");
            let count = script.iter().filter(|op| **op != Op::Same).count();
            assert_eq!(count, *edits, "{before} -> {after}: {script:?}");
        }
    }

    #[test]
    fn runs_of_changes_get_headings_and_context() {
        let before = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n";
        let after = "1\n2\nthree\n4\n5\n6\n7\n8\n9\n10\n11\ntwelve\n";
        let rows = lines(before, after, 1);
        let text: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(
            text,
            [
                "@@ -2,3 +2,3 @@",
                "2",
                "3",
                "three",
                "4",
                "@@ -11,2 +11,2 @@",
                "11",
                "12",
                "twelve"
            ]
        );
        assert_eq!(rows[3].old, None);
        assert_eq!(rows[3].new, Some(3));
        assert_eq!(rows[2].old, Some(3));
        assert_eq!(rows[5].hunk, 2);
        // Close enough, they share a heading.
        let rows = lines(before, after, 5);
        assert_eq!(rows.iter().filter(|r| r.op.is_none()).count(), 1);
        assert!(lines(before, before, 3).is_empty());
    }

    #[test]
    fn an_added_file_starts_from_nothing() {
        let rows = lines("", "a\nb\n", 3);
        assert_eq!(rows[0].text, "@@ -0,0 +1,2 @@");
        let rows = lines("a\nb\n", "", 3);
        assert_eq!(rows[0].text, "@@ -1,2 +0,0 @@");
    }

    #[test]
    fn a_huge_rewrite_falls_back_without_searching_forever() {
        let a: Vec<String> = (0..3000).map(|n| format!("a{n}")).collect();
        let b: Vec<String> = (0..3000).map(|n| format!("b{n}")).collect();
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let b: Vec<&str> = b.iter().map(String::as_str).collect();
        let script = ops(&a, &b);
        assert_eq!(apply(&a, &b, &script), b);
    }
}
