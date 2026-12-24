//! Fit to Release: builds the PDF a player would have released, and lets the other side open it.
pub mod levels;
pub mod pdf;
#[cfg(target_arch = "wasm32")]
mod web;

use levels::{Level, Line, Part, Puzzle, Tag};
use pdfleak::{Kind, Limits};
use serde_json::{Value, json};

/// What was done to a piece of text.
pub const OPEN: u8 = 0;
pub const COVER: u8 = 1;
pub const CUT: u8 = 2;
pub const LABEL: u8 = 3;

/// Everything the player has decided.
#[derive(Clone)]
pub struct Desk {
    pub pieces: Vec<u8>,
    pub parts: Vec<u8>,
}

impl Desk {
    pub fn new(level: &Level) -> Self {
        let mut pieces = vec![OPEN; level.pieces()];
        for piece in level.barred {
            pieces[*piece] = COVER;
        }
        Desk {
            pieces,
            parts: vec![0; level.parts.len()],
        }
    }

    /// One digit per piece, a dot, one digit per file part.
    pub fn parse(level: &Level, state: &str) -> Option<Self> {
        let (pieces, parts) = state.split_once('.')?;
        let digits = |s: &str| s.bytes().map(|b| b.wrapping_sub(b'0')).collect::<Vec<u8>>();
        let desk = Desk {
            pieces: digits(pieces),
            parts: digits(parts),
        };
        let last = if level.label { LABEL } else { CUT };
        let fits = desk.pieces.len() == level.pieces()
            && desk.pieces.iter().all(|p| *p <= last)
            && desk.parts.len() == level.parts.len()
            && level
                .parts
                .iter()
                .zip(&desk.parts)
                .all(|(p, o)| (*o as usize) < p.options().len());
        fits.then_some(desk)
    }

    fn option(&self, level: &Level, wanted: fn(&Part) -> bool) -> Option<u8> {
        level.parts.iter().position(wanted).map(|i| self.parts[i])
    }

    pub fn saved_as_update(&self, level: &Level) -> bool {
        self.option(level, |p| matches!(p, Part::Save)) == Some(0)
    }

    pub fn cropped(&self, level: &Level) -> bool {
        self.option(level, |p| matches!(p, Part::Crop)) == Some(0)
    }

    pub fn present(&self, line: &Line) -> bool {
        line.when
            .is_none_or(|(part, option)| self.parts[part] == option)
    }

    /// The file before anyone worked on it.
    fn as_received(&self, level: &Level) -> Desk {
        let mut old = Desk::new(level);
        for (part, option) in level.parts.iter().zip(&mut old.parts) {
            if matches!(part, Part::Version { .. }) {
                *option = 1;
            }
        }
        old
    }

    /// An applied redaction mark cuts the text, as the tool would.
    pub fn treatment(&self, level: &Level, piece: usize) -> u8 {
        let applied = level
            .parts
            .iter()
            .zip(&self.parts)
            .any(|(p, o)| matches!(p, Part::Mark { chunk, .. } if *chunk == piece) && *o == 1);
        if applied { CUT } else { self.pieces[piece] }
    }

    /// Comments that were turned into lines of the page.
    pub fn printed(&self, level: &Level) -> Vec<&'static str> {
        let parts = level.parts.iter().zip(&self.parts);
        parts
            .filter_map(|(p, o)| match p {
                Part::Comment { text, .. } if *o == 1 => Some(*text),
                _ => None,
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    /// Whether the real checker reported it. Otherwise the game's own check did.
    pub engine: bool,
    /// The checker's name for it, or the game's.
    pub kind: &'static str,
    pub title: String,
    pub text: String,
    pub why: String,
    /// The piece on the page, if there is one.
    pub piece: Option<usize>,
}

fn explain(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::CoveredText => (
            "Under a bar",
            "The bar was drawn on top. The words are still in the file and can be copied out.",
        ),
        Kind::UnappliedRedaction => (
            "Under a mark",
            "The mark was never applied. It shows where the secret is and removes nothing.",
        ),
        Kind::HiddenAnnotation => (
            "In a hidden comment",
            "Hidden comments are not printed, but they are in the file for anyone who looks.",
        ),
        Kind::TextOutsidePage => (
            "Outside the visible page",
            "Cropping hides the strip and keeps its text. Undoing the crop brings it back.",
        ),
        Kind::EarlierRevision => (
            "In an earlier version",
            "Your changes were added after the old version, and the old version is still in the file.",
        ),
        Kind::Attachment => (
            "In the name of an attachment",
            "Many PDF readers list the attached files by name, and other tools can too.",
        ),
        Kind::PersonalMetadata | Kind::Metadata => (
            "In the file properties",
            "Most PDF readers show the file properties in a menu.",
        ),
        _ => (
            "In the file",
            "It is not visible on the page, but it is in the file.",
        ),
    }
}

/// The words of a finding that matter: a whole old version would be too long to read.
fn excerpt(text: &str, term: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < 10 {
        return text.to_string();
    }
    let first = term.split(' ').next().unwrap_or(term);
    let at = words.iter().position(|w| w.contains(first)).unwrap_or(0);
    let (from, to) = (at.saturating_sub(3), (at + 4).min(words.len()));
    format!("... {} ...", words[from..to].join(" "))
}

/// The other side opens the file.
pub fn judge(level: &Level, desk: &Desk) -> Vec<Problem> {
    let bytes = pdf::build(level, desk);
    let report = pdfleak::check(&bytes, &Limits::default());
    let mut out: Vec<Problem> = Vec::new();
    if !report.gaps.is_empty() {
        // Our own files are always readable, so this would be a fault of the game.
        out.push(Problem {
            engine: true,
            kind: "not_checked",
            title: "The file could not be fully checked".into(),
            text: report.gaps.join("; "),
            why: "This is a fault in the game, not in your work.".into(),
            piece: None,
        });
    }
    let mut known = [false; 4];
    // The one fact that must stay readable, not only findable.
    let mut night = true;

    // The page itself.
    for (line, start) in level.lines.iter().zip(level.starts()) {
        let present = desk.present(line);
        for (i, chunk) in line.chunks.iter().enumerate() {
            let piece = start + i;
            let how = desk.treatment(level, piece);
            let covered = report
                .items
                .iter()
                .any(|f| f.kind == Kind::CoveredText && f.text.contains(chunk.text));
            let mut add = |engine, kind, title: &str, why: &str| {
                out.push(Problem {
                    engine,
                    kind,
                    title: title.into(),
                    text: chunk.text.into(),
                    why: why.into(),
                    piece: Some(piece),
                });
            };
            match chunk.tag {
                Tag::Keep if !present => {
                    // A replaced sentence of the edited version is not missed.
                    if line.when.is_some_and(|(_, option)| option == 1) {
                        add(
                            false,
                            "missing",
                            "Missing from the page",
                            "It was in the file as received, it is not on the list, and it is gone.",
                        );
                    }
                }
                Tag::Keep if how != OPEN => {
                    add(
                        false,
                        "too_much",
                        "Hidden for no reason",
                        "It is not on the list. The public has a right to read it.",
                    );
                }
                Tag::Keep if line.outside && desk.cropped(level) => {
                    add(
                        false,
                        "missing",
                        "Not on the visible page",
                        "It is not on the list, and a reader cannot see it.",
                    );
                }
                Tag::Secret(_) if !present => {}
                Tag::Secret(_) if how == COVER && covered => {
                    let (title, why) = explain(Kind::CoveredText);
                    add(true, Kind::CoveredText.name(), title, why);
                }
                Tag::Secret(_) if how == OPEN && !line.outside => {
                    let marked = level.parts.iter().zip(&desk.parts).any(|(p, o)| {
                        matches!(p, Part::Mark { chunk, .. } if *chunk == piece) && *o == 0
                    });
                    if !marked {
                        add(
                            false,
                            "plain",
                            "In plain sight",
                            "It is on the list and anyone can read it.",
                        );
                    }
                }
                Tag::Secret(_) if how == OPEN && !desk.cropped(level) => {
                    add(
                        false,
                        "plain",
                        "In plain sight",
                        "It is on the list and anyone can read it.",
                    );
                }
                Tag::Secret(_) if how == CUT => {
                    if let Puzzle::Width(names) = level.puzzle {
                        let fits: Vec<_> = names
                            .iter()
                            .filter(|n| n.len() == chunk.text.len())
                            .collect();
                        if let [name] = fits[..] {
                            let why = format!(
                                "The text is gone, but the bar is exactly {} characters long. Of the names on this page only {name} fits.",
                                name.len()
                            );
                            add(false, "bar_length", "By the length of the bar", &why);
                        }
                    }
                }
                Tag::Fact(3) => {
                    known[3] |= how == OPEN || how == COVER;
                    night &= how == OPEN;
                }
                Tag::Fact(n) => {
                    known[n] |= how == OPEN || how == COVER;
                    if how == COVER && covered {
                        let (title, why) = explain(Kind::CoveredText);
                        add(true, Kind::CoveredText.name(), title, why);
                    }
                }
                _ => {}
            }
        }
    }

    // What the checker found in the rest of the file.
    for found in report.items.iter().filter(|f| f.kind != Kind::CoveredText) {
        for secret in &level.secrets {
            let lower = found.text.to_lowercase();
            let Some(term) = secret
                .terms
                .iter()
                .find(|t| lower.contains(&t.to_lowercase()))
            else {
                continue;
            };
            let (title, why) = explain(found.kind);
            let text = excerpt(&found.text, term);
            let piece = level.lines.iter().zip(level.starts()).find_map(|(l, s)| {
                let on_page =
                    matches!(found.kind, Kind::UnappliedRedaction | Kind::TextOutsidePage);
                let at = l
                    .chunks
                    .iter()
                    .position(|c| c.tag != Tag::Keep && found.text.contains(c.text))?;
                on_page.then_some(s + at)
            });
            out.push(Problem {
                engine: true,
                kind: found.kind.name(),
                title: title.into(),
                text,
                why: why.into(),
                piece,
            });
        }
        if let Puzzle::Register { facts, .. } = level.puzzle {
            for (n, (_, _, value)) in facts.iter().enumerate() {
                let personal = matches!(found.kind, Kind::Metadata | Kind::PersonalMetadata);
                // The night shift is in the title and may be known.
                if personal && n != 3 && found.text.contains(value) {
                    known[n] = true;
                    let (title, why) = explain(found.kind);
                    out.push(Problem {
                        engine: true,
                        kind: found.kind.name(),
                        title: title.into(),
                        text: found.text.clone(),
                        why: why.into(),
                        piece: None,
                    });
                }
            }
        }
    }

    // The parts, as a person would read them.
    for (part, option) in level.parts.iter().zip(&desk.parts) {
        let mut add = |kind, title: &str, text: &str, why: &str| {
            out.push(Problem {
                engine: false,
                kind,
                title: title.into(),
                text: text.into(),
                why: why.into(),
                piece: None,
            });
        };
        let names = |text: &str| {
            level
                .secrets
                .iter()
                .any(|s| s.terms.iter().any(|t| text.contains(t)))
        };
        match part {
            Part::Property {
                value,
                needed: Some(why),
                ..
            } if *option == 1 => add("missing", "Missing from the file", value, why),
            Part::Comment {
                text,
                needed: Some(why),
                ..
            } if *option != 1 => add("missing", "Not on the page", text, why),
            Part::Comment { text, .. } if *option == 1 && names(text) => {
                add(
                    "plain",
                    "Printed on the page",
                    text,
                    "It is on the list, and now everyone can read it.",
                );
            }
            Part::Mark {
                text,
                needed: Some(why),
                ..
            } if *option == 0 => add("stray_mark", "A mark left on the page", text, why),
            Part::Attachment {
                name,
                needed: Some(why),
                ..
            } if *option == 2 => add("missing", "Missing from the file", name, why),
            Part::Attachment { body, .. } if *option != 2 && names(body) => {
                let shown = part.kept_name(*option).unwrap_or_default();
                add(
                    "attachment_contents",
                    "Inside an attachment",
                    shown,
                    "They opened the attachment. It lists people by name.",
                );
            }
            _ => {}
        }
    }

    if let Puzzle::Register {
        rows,
        facts,
        at_least,
        may_hide,
        ..
    } = level.puzzle
    {
        let fits: Vec<&str> = rows
            .iter()
            .filter(|r| {
                facts
                    .iter()
                    .zip(known)
                    .all(|((_, c, v), k)| !k || r[*c] == *v)
            })
            .map(|r| r[0])
            .collect();
        let mut add = |kind, title: &str, text: String, why: String| {
            out.push(Problem {
                engine: false,
                kind,
                title: title.into(),
                text,
                why,
                piece: None,
            });
        };
        if fits.len() < at_least {
            let told: Vec<&str> = facts
                .iter()
                .zip(known)
                .filter(|(_, k)| *k)
                .map(|(f, _)| f.0)
                .collect();
            add(
                "inferred",
                "By comparing with the staff list",
                fits.join(", "),
                format!(
                    "Your file still says: {}. On the staff list that fits {} of {}. At least {at_least} must fit.",
                    told.join("; "),
                    fits.len(),
                    rows.len()
                ),
            );
        }
        let hidden = known.iter().filter(|k| !**k).count();
        if hidden > may_hide {
            add(
                "too_much",
                "Too much is hidden",
                format!("{hidden} facts of {}", facts.len()),
                format!("You may hide {may_hide} at most, or the complaint cannot be judged."),
            );
        }
        if !night {
            add(
                "too_much",
                "Hidden for no reason",
                "on the night shift".into(),
                "The complaint is about the night shift. This fact must stay.".into(),
            );
        }
    }
    out
}

fn tag_of(level: &Level, piece: usize) -> Option<usize> {
    level
        .parts
        .iter()
        .position(|p| matches!(p, Part::Mark { chunk, .. } if *chunk == piece))
}

/// Everything the page shows, without the answers.
pub fn describe() -> Value {
    let levels: Vec<Value> = levels::all()
        .iter()
        .map(|level| {
            let lines: Vec<Value> = level
                .lines
                .iter()
                .zip(level.starts())
                .map(|(l, start)| {
                    let chunks: Vec<&str> = l.chunks.iter().map(|c| c.text).collect();
                    let marks: Vec<Option<usize>> = (0..chunks.len()).map(|i| tag_of(level, start + i)).collect();
                    json!({"start": start, "head": l.style == levels::Style::Head, "chunks": chunks,
                        "marks": marks, "when": l.when, "outside": l.outside})
                })
                .collect();
            let parts: Vec<Value> = level
                .parts
                .iter()
                .map(|p| {
                    let (title, text) = p.describe();
                    let kind = match p {
                        Part::Crop => "crop",
                        Part::Comment { .. } => "comment",
                        _ => "other",
                    };
                    json!({"title": title, "text": text, "kind": kind, "options": p.options()})
                })
                .collect();
            let register = match level.puzzle {
                Puzzle::Register { columns, rows, .. } => json!({"columns": columns, "rows": rows}),
                _ => Value::Null,
            };
            json!({"title": level.title, "story": level.story, "hide": level.hide, "keep": level.keep,
                "pieces": level.pieces(), "lines": lines, "parts": parts, "register": register,
                "label": level.label, "start": Desk::new(level).pieces, "lesson": level.lesson})
        })
        .collect();
    json!({"withheld": pdf::WITHHELD, "levels": levels})
}

/// What pdfleak counts as a finding in this PDF. After a clean release that is only what may stay.
pub fn listed(level: &Level, desk: &Desk) -> Vec<String> {
    let report = pdfleak::check(&pdf::build(level, desk), &Limits::default());
    report.findings().map(|f| f.text.clone()).collect()
}

fn read(request: &str) -> Option<(Level, Desk)> {
    let (number, state) = request.split_once(':')?;
    let level = levels::all().into_iter().nth(number.parse().ok()?)?;
    let desk = Desk::parse(&level, state)?;
    Some((level, desk))
}

/// `request` is the level's number, a colon and the state.
pub fn release(request: &str) -> Value {
    let Some((level, desk)) = read(request) else {
        return json!({"error": "not a valid state"});
    };
    let problems: Vec<Value> = judge(&level, &desk)
        .iter()
        .map(|p| json!({"engine": p.engine, "kind": p.kind, "title": p.title, "text": p.text, "why": p.why, "piece": p.piece}))
        .collect();
    json!({"problems": problems, "listed": listed(&level, &desk)})
}

pub fn file(request: &str) -> Vec<u8> {
    read(request)
        .map(|(level, desk)| pdf::build(&level, &desk))
        .unwrap_or_default()
}
