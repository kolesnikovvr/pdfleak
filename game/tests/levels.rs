//! Recorded solutions pass; the usual mistakes fail for the stated reason.
use fit_to_release::levels::{Puzzle, Tag, all};
use fit_to_release::{Desk, judge, listed};
use std::collections::BTreeSet;

/// Treatment for all secrets, then the options of the file parts.
/// `flip` sets single pieces to a treatment, by their text.
struct Try {
    secrets: u8,
    parts: &'static str,
    flip: &'static [(&'static str, u8)],
    /// Kinds of problem that must appear, and no others. Empty: a clean release.
    expect: &'static [&'static str],
}

const fn t(
    secrets: u8,
    parts: &'static str,
    flip: &'static [(&'static str, u8)],
    expect: &'static [&'static str],
) -> Try {
    Try {
        secrets,
        parts,
        flip,
        expect,
    }
}

fn tries() -> Vec<Vec<Try>> {
    vec![
        vec![
            t(2, "", &[], &[]),
            t(0, "", &[], &["plain"]),
            t(1, "", &[], &["covered_text"]),
            t(2, "", &[("The office forgot", 2)], &["too_much"]),
        ],
        vec![
            t(2, "", &[], &[]),
            t(2, "", &[("HALE-T", 0)], &["plain"]),
            t(2, "", &[("Hale Street", 2)], &["too_much"]),
            t(1, "", &[], &["covered_text"]),
        ],
        vec![
            t(2, "112", &[], &[]),
            t(0, "112", &[("0555 0119", 2)], &[]),
            t(0, "112", &[], &["plain"]),
            t(
                0,
                "000",
                &[("0555 0119", 2)],
                &["unapplied_redaction", "stray_mark"],
            ),
            t(0, "111", &[("0555 0119", 2)], &["too_much"]),
            t(1, "002", &[], &["covered_text", "unapplied_redaction"]),
            t(2, "112", &[("Phone", 2)], &["too_much"]),
        ],
        vec![
            t(2, "0101", &[], &[]),
            t(2, "0000", &[], &["personal_metadata"]),
            t(2, "0100", &[], &["personal_metadata"]),
            t(2, "1111", &[], &["missing"]),
            t(1, "0101", &[], &["covered_text"]),
        ],
        vec![
            t(2, "212", &[], &[]),
            t(2, "000", &[], &["hidden_annotation", "missing"]),
            t(2, "222", &[], &["missing"]),
            t(2, "111", &[], &["plain"]),
        ],
        vec![
            t(2, "1", &[], &[]),
            t(
                0,
                "0",
                &[("7702 1184 3096", 2)],
                &["text_outside_page", "missing"],
            ),
            t(0, "1", &[("7702 1184 3096", 2)], &["plain"]),
            t(2, "0", &[], &["missing"]),
            t(1, "1", &[], &["covered_text"]),
        ],
        vec![
            t(2, "11", &[], &[]),
            t(0, "00", &[], &["earlier_revision", "missing"]),
            t(0, "01", &[], &["missing"]),
            t(2, "10", &[], &["earlier_revision"]),
            t(0, "11", &[], &["plain"]),
        ],
        vec![
            t(2, "0211", &[], &[]),
            t(2, "1211", &[], &[]),
            t(2, "0201", &[], &["attachment"]),
            t(2, "0111", &[], &["attachment_contents"]),
            t(2, "2221", &[], &["missing"]),
            t(2, "0210", &[], &["earlier_revision", "attachment"]),
        ],
        vec![
            t(3, "", &[], &[]),
            t(3, "", &[("B. L.", 2)], &[]),
            t(2, "", &[], &["bar_length"]),
            t(1, "", &[], &["covered_text"]),
            t(3, "", &[("B. L.", 0)], &["plain"]),
        ],
        vec![
            t(
                0,
                "01",
                &[("in 2009", 2), ("Olden", 2), ("to Olden", 2)],
                &[],
            ),
            t(
                0,
                "01",
                &[("in 2009", 3), ("Olden", 3), ("to Olden", 3)],
                &[],
            ),
            t(0, "01", &[], &["inferred"]),
            t(0, "01", &[("in 2009", 2), ("Olden", 2)], &["inferred"]),
            t(
                0,
                "00",
                &[("in 2009", 2), ("Olden", 2), ("to Olden", 2)],
                &["metadata", "inferred"],
            ),
            t(0, "01", &[("a pilot", 2), ("in 2009", 2)], &["inferred"]),
            t(
                0,
                "01",
                &[
                    ("a pilot", 2),
                    ("in 2009", 2),
                    ("Olden", 2),
                    ("to Olden", 2),
                ],
                &["too_much"],
            ),
            t(
                0,
                "01",
                &[
                    ("on the night shift", 1),
                    ("in 2009", 2),
                    ("Olden", 2),
                    ("to Olden", 2),
                ],
                &["too_much"],
            ),
            t(
                0,
                "01",
                &[("in 2009", 1), ("Olden", 2), ("to Olden", 2)],
                &["covered_text", "inferred"],
            ),
        ],
    ]
}

#[test]
fn solutions_pass_and_mistakes_fail() {
    let levels = all();
    let tries = tries();
    assert_eq!(levels.len(), tries.len());
    for (n, (level, tries)) in levels.iter().zip(&tries).enumerate() {
        for (m, try_) in tries.iter().enumerate() {
            let mut desk = Desk::new(level);
            for (i, chunk) in level.lines.iter().flat_map(|l| &l.chunks).enumerate() {
                if matches!(chunk.tag, Tag::Secret(_)) {
                    desk.pieces[i] = try_.secrets;
                }
                if let Some((_, how)) = try_.flip.iter().find(|(text, _)| *text == chunk.text) {
                    desk.pieces[i] = *how;
                }
            }
            desk.parts = try_.parts.bytes().map(|b| b - b'0').collect();
            assert_eq!(
                desk.parts.len(),
                level.parts.len(),
                "level {} try {m}",
                n + 1
            );
            let found = judge(level, &desk);
            let kinds: BTreeSet<&str> = found.iter().map(|p| p.kind).collect();
            let expect: BTreeSet<&str> = try_.expect.iter().copied().collect();
            assert_eq!(kinds, expect, "level {} try {m}: {found:#?}", n + 1);
            // The saved PDF of a clean release passes the real checker, except that pdfleak lists
            // the two attachments of the eighth file, which the page must explain.
            if expect.is_empty() {
                assert_eq!(
                    listed(level, &desk).len(),
                    if n == 7 { 2 } else { 0 },
                    "level {} try {m}",
                    n + 1
                );
            }
        }
    }
}

/// Every state in which no piece is merely covered: how many are clean, and that the untouched
/// file never is.
#[test]
fn few_ways_to_be_clean() {
    for (n, level) in all().iter().enumerate() {
        assert!(
            !judge(level, &Desk::new(level)).is_empty(),
            "level {} starts solved",
            n + 1
        );
        // Pieces that must stay are left alone; hiding them is covered by the test above.
        let open: Vec<usize> = level
            .lines
            .iter()
            .flat_map(|l| &l.chunks)
            .enumerate()
            .filter(|(_, c)| c.tag != Tag::Keep)
            .map(|(i, _)| i)
            .collect();
        let sizes: Vec<usize> = level.parts.iter().map(|p| p.options().len()).collect();
        let combos: usize = sizes.iter().product();
        let mut clean = 0;
        for mask in 0..1usize << open.len() {
            for combo in 0..combos {
                let mut desk = Desk::new(level);
                for (bit, piece) in open.iter().enumerate() {
                    let hide = if matches!(level.puzzle, Puzzle::Width(_)) {
                        3
                    } else {
                        2
                    };
                    desk.pieces[*piece] = if mask >> bit & 1 == 1 { hide } else { 0 };
                }
                let mut rest = combo;
                for (option, size) in desk.parts.iter_mut().zip(&sizes) {
                    *option = (rest % size) as u8;
                    rest /= size;
                }
                clean += usize::from(judge(level, &desk).is_empty());
            }
        }
        println!("level {}: {clean} clean of {}", n + 1, combos << open.len());
        // The third file has two equal ways for each mark: apply it, or cut by hand.
        assert!((1..=16).contains(&clean), "level {}: {clean}", n + 1);
    }
}

#[test]
fn text_fits_the_sheet() {
    for level in all() {
        for line in &level.lines {
            let wide: usize = line.chunks.iter().map(|c| c.text.len() + 1).sum();
            assert!(wide <= 58 && line.chunks.iter().all(|c| c.text.is_ascii()));
        }
        assert!(level.pieces() > 0);
    }
}
