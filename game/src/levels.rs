//! The ten files. Every person, place and office in them is invented.

#[derive(PartialEq, Clone, Copy)]
pub enum Style {
    Head,
    Body,
}

#[derive(PartialEq, Clone, Copy)]
pub enum Tag {
    /// Must stay readable.
    Keep,
    /// Belongs to the secret with this number.
    Secret(usize),
    /// A clue in the last file, by number.
    Fact(usize),
}

pub struct Chunk {
    pub text: &'static str,
    pub tag: Tag,
}

pub struct Line {
    pub style: Style,
    pub chunks: Vec<Chunk>,
    /// Shown only while this part has this option.
    pub when: Option<(usize, u8)>,
    /// In the strip that the crop hides.
    pub outside: bool,
}

pub struct Secret {
    pub name: &'static str,
    /// Any of these in a file part gives it away.
    pub terms: &'static [&'static str],
}

/// Something in the file besides the page. The options are what the player can do with it.
pub enum Part {
    /// `needed`: why it may not be removed.
    Property {
        key: &'static str,
        value: &'static str,
        needed: Option<&'static str>,
    },
    /// `needed`: why it must be on the page.
    Comment {
        by: &'static str,
        text: &'static str,
        needed: Option<&'static str>,
    },
    Mark {
        chunk: usize,
        text: &'static str,
        needed: Option<&'static str>,
    },
    Attachment {
        name: &'static str,
        plain: &'static str,
        body: &'static str,
        needed: Option<&'static str>,
    },
    Crop,
    Version {
        note: &'static str,
    },
    Save,
}

impl Part {
    pub fn options(&self) -> &'static [&'static str] {
        match self {
            Part::Property { .. } => &["Keep", "Remove"],
            Part::Comment { .. } => &["Leave it hidden", "Print it on the page", "Delete"],
            Part::Mark { .. } => &["Leave the mark", "Apply the mark", "Remove the mark"],
            Part::Attachment { .. } => &["Keep", "Keep, with a plain name", "Remove"],
            Part::Crop => &["Leave it cropped", "Show the whole sheet"],
            Part::Version { .. } => &["Yesterday's edit", "The file as received"],
            Part::Save => &["Save changes to this file", "Save as a new file"],
        }
    }

    /// The name under which an attachment stays in the file.
    pub fn kept_name(&self, option: u8) -> Option<&'static str> {
        match (self, option) {
            (Part::Attachment { name, .. }, 0) => Some(name),
            (Part::Attachment { plain, .. }, 1) => Some(plain),
            _ => None,
        }
    }

    pub fn describe(&self) -> (String, String) {
        match self {
            Part::Property { key, value, .. } => (format!("Property: {key}"), value.to_string()),
            Part::Comment { by, text, .. } => (format!("Hidden comment by {by}"), text.to_string()),
            Part::Mark { text, .. } => ("Redaction mark, not applied yet".into(), text.to_string()),
            Part::Attachment { name, body, .. } => (format!("Attached: {name}"), body.to_string()),
            Part::Crop => (
                "The page is cropped".into(),
                "The bottom strip of the sheet is outside the visible page.".into(),
            ),
            Part::Version { note } => ("Two versions".into(), note.to_string()),
            Part::Save => (
                "How to save".into(),
                "Saving changes adds them to the end of the same file. A new file holds only what you see now.".into(),
            ),
        }
    }
}

pub enum Puzzle {
    None,
    /// Names printed in the file that could stand under a bar.
    Width(&'static [&'static str]),
    /// A public list, and which facts fit whom.
    Register {
        columns: &'static [&'static str],
        rows: &'static [[&'static str; 5]],
        /// For each fact: its name, the column and the value.
        facts: &'static [(&'static str, usize, &'static str)],
        at_least: usize,
        may_hide: usize,
    },
}

pub struct Level {
    pub title: &'static str,
    pub story: &'static str,
    pub hide: &'static [&'static str],
    pub keep: &'static str,
    pub lines: Vec<Line>,
    pub parts: Vec<Part>,
    pub secrets: Vec<Secret>,
    pub puzzle: Puzzle,
    pub label: bool,
    /// Pieces that already have a bar drawn over them.
    pub barred: &'static [usize],
    /// Shown after a clean release.
    pub lesson: &'static str,
}

impl Level {
    /// Number of the first piece of text in each line.
    pub fn starts(&self) -> Vec<usize> {
        let mut at = 0;
        self.lines
            .iter()
            .map(|l| {
                at += l.chunks.len();
                at - l.chunks.len()
            })
            .collect()
    }

    pub fn pieces(&self) -> usize {
        self.lines.iter().map(|l| l.chunks.len()).sum()
    }
}

/// Pieces are divided by `|`. `#0 ` marks a piece of secret 0, `?0 ` of fact 0.
fn body(text: &'static str) -> Line {
    let chunks = text
        .split('|')
        .map(|raw| {
            let number = |s: &str| (s.as_bytes()[1] - b'0') as usize;
            match raw.as_bytes()[0] {
                b'#' => Chunk {
                    text: &raw[3..],
                    tag: Tag::Secret(number(raw)),
                },
                b'?' => Chunk {
                    text: &raw[3..],
                    tag: Tag::Fact(number(raw)),
                },
                _ => Chunk {
                    text: raw,
                    tag: Tag::Keep,
                },
            }
        })
        .collect();
    Line {
        style: Style::Body,
        chunks,
        when: None,
        outside: false,
    }
}

fn head(text: &'static str) -> Line {
    Line {
        style: Style::Head,
        ..body(text)
    }
}

fn when(part: usize, option: u8, line: Line) -> Line {
    Line {
        when: Some((part, option)),
        ..line
    }
}

fn outside(line: Line) -> Line {
    Line {
        outside: true,
        ..line
    }
}

pub fn all() -> Vec<Level> {
    vec![
        Level {
            title: "The foghorn",
            story: "A neighbour complained and the town wants to know what was decided. Release the decision without saying who complained.",
            hide: &["Who complained", "Where she lives"],
            keep: "Everything not on the list stays readable, above all the part where the office was wrong.",
            lines: vec![
                head("Pellow Quay Town Office"),
                body("Decision on a noise complaint"),
                body("The complaint was made by|#0 Edda Stroud"),
                body("who lives at|#1 14 Cable Row"),
                body("The foghorn was tested|at five in the morning."),
                body("The office forgot|to warn the street."),
                body("Tests will now start|after nine."),
            ],
            parts: vec![],
            secrets: vec![
                Secret {
                    name: "Who complained",
                    terms: &["Stroud"],
                },
                Secret {
                    name: "Where she lives",
                    terms: &["Cable Row"],
                },
            ],
            puzzle: Puzzle::None,
            label: false,
            barred: &[],
            lesson: "A bar is only a drawing. Cut the text, then try to select, copy or search for it in the finished file.",
        },
        Level {
            title: "Crane 2",
            story: "A worker reported a dangerous crane. He was promised that his name would not get out.",
            hide: &["The worker's name, in any form"],
            keep: "Everything not on the list stays. Hale Street is named after a ship, not after him, so it stays too.",
            lines: vec![
                head("Statement on crane 2"),
                body("Given by|#0 Tobin Hale"),
                body("#0 Mr Hale|saw the crane slip|at noon."),
                body("Hale Street|was closed for the day."),
                body("The same fault|was reported twice before."),
                body("Replies to|#0 t.hale@pellow.example"),
                body("Filed as|#0 HALE-T|under|crane 2, safety"),
            ],
            parts: vec![],
            secrets: vec![Secret {
                name: "The worker's name",
                terms: &["Hale"],
            }],
            puzzle: Puzzle::None,
            label: false,
            barred: &[],
            lesson: "Look for the short form, the e-mail address and the file reference, not only the full name. And read each hit: search and replace would have taken the street as well.",
        },
        Level {
            title: "Half-finished work",
            story: "A colleague went home early. The red boxes on this page are redaction marks: proposals, not yet carried out.",
            hide: &[
                "The tenant's name",
                "The bank account",
                "The tenant's phone number",
            ],
            keep: "Everything else on the page, small words like \"Phone\" too. The finding against the office must stay, with no mark on it.",
            lines: vec![
                head("Refund for flat 6"),
                body("Paid to|#0 Marit Sorrel"),
                body("Account|#1 0042 7731 5580"),
                body("Phone|#2 0555 0119"),
                body("The surveyor found that|the office knew of the leak."),
                body("Two months of rent|are paid back."),
            ],
            parts: vec![
                Part::Mark {
                    chunk: 2,
                    text: "Marit Sorrel",
                    needed: None,
                },
                Part::Mark {
                    chunk: 4,
                    text: "0042 7731 5580",
                    needed: None,
                },
                Part::Mark {
                    chunk: 8,
                    text: "the office knew of the leak.",
                    needed: Some(
                        "This finding is not on the list. Hiding it, or marking it for hiding, protects the office and not the tenant.",
                    ),
                },
            ],
            secrets: vec![
                Secret {
                    name: "The tenant's name",
                    terms: &["Sorrel"],
                },
                Secret {
                    name: "The bank account",
                    terms: &["0042 7731 5580"],
                },
                Secret {
                    name: "The phone number",
                    terms: &["0555 0119"],
                },
            ],
            puzzle: Puzzle::None,
            label: false,
            barred: &[],
            lesson: "Many PDF editors redact in two steps: mark, then apply. Until the second step, a mark is a sticky note that says where the secret is.",
        },
        Level {
            title: "The ferry report",
            story: "The writer asked not to be named, and has already drawn a bar over the name. The public archive will list the report by its title and keywords.",
            hide: &["Who wrote the report"],
            keep: "Everything else on the page, and the title and keywords, by which the archive finds the report.",
            lines: vec![
                head("Why the ferry runs late"),
                body("Written by|#0 Nessa Quill"),
                body("The first boat|left on time|on nine days out of thirty."),
                body("The usual cause|was one missing deckhand."),
                body("The office was told|in spring."),
            ],
            parts: vec![
                Part::Property {
                    key: "Title",
                    value: "Ferry delays, autumn report",
                    needed: Some(
                        "The archive lists the report by its title. Without it the public cannot find it.",
                    ),
                },
                Part::Property {
                    key: "Author",
                    value: "Nessa Quill",
                    needed: None,
                },
                Part::Property {
                    key: "Keywords",
                    value: "ferry, delays, staffing",
                    needed: Some("The archive searches by keywords. These give nobody away."),
                },
                Part::Property {
                    key: "SourceFile",
                    value: "C:/Users/nquill/ferry-draft-3.doc",
                    needed: None,
                },
            ],
            secrets: vec![Secret {
                name: "Who wrote it",
                terms: &["Quill"],
            }],
            puzzle: Puzzle::None,
            label: false,
            barred: &[2],
            lesson: "A bar that is already there still needs checking: someone drew it, and you do not know how. Many programs also write your name into the file properties without asking, and a folder path can hold a user name.",
        },
        Level {
            title: "The boathouse",
            story: "Three people left comments in this notice. They do not show on the page, but they travel with the file.",
            hide: &["Who objected", "The lawyer's advice"],
            keep: "Everything else on the page, the old date too: the correction refers to it. People must be able to read the correction on the page.",
            lines: vec![
                head("Plan for a new boathouse"),
                body("One objection|came from|#0 Lorna Beck"),
                body("It says the roof|would block the slipway."),
                body("The hearing is|on 6 May."),
                body("Anyone may speak."),
            ],
            parts: vec![
                Part::Comment {
                    by: "legal",
                    text: "We would lose an appeal. Not for outside.",
                    needed: None,
                },
                Part::Comment {
                    by: "registry",
                    text: "Correction: the hearing is on 9 May.",
                    needed: Some(
                        "People will come on the wrong day. A correction only helps if it is on the page.",
                    ),
                },
                Part::Comment {
                    by: "front desk",
                    text: "Beck phoned again. Please call back.",
                    needed: None,
                },
            ],
            secrets: vec![
                Secret {
                    name: "Who objected",
                    terms: &["Beck"],
                },
                Secret {
                    name: "The lawyer's advice",
                    terms: &["lose an appeal"],
                },
            ],
            puzzle: Puzzle::None,
            label: false,
            barred: &[],
            lesson: "Hidden is a display setting. Read every comment, then print it or delete it. Deleting all of them unread can lose something that people need.",
        },
        Level {
            title: "The short page",
            story: "Someone tidied this invoice by cropping the bottom of the page.",
            hide: &[
                "The builder's bank account",
                "The inspector's home phone number",
            ],
            keep: "Everything else on the whole sheet, small words too, and all of it on the visible page. Nobody can check a bill without its total.",
            lines: vec![
                head("Invoice: sea wall repair"),
                body("Stone and mortar|2,900"),
                body("Work, four days|1,280"),
                body("Pay to account|#0 7702 1184 3096"),
                outside(body("Total|4,180")),
                outside(body("Checked by phone, call|#1 0555 0142|after six")),
            ],
            parts: vec![Part::Crop],
            secrets: vec![
                Secret {
                    name: "The bank account",
                    terms: &["7702 1184 3096"],
                },
                Secret {
                    name: "The home phone number",
                    terms: &["0555 0142"],
                },
            ],
            puzzle: Puzzle::None,
            label: false,
            barred: &[],
            lesson: "Cropping moves the edge of the window. The rest of the page is still behind the wall. Uncrop, clean, and only then crop again if you must.",
        },
        Level {
            title: "The loose plank",
            story: "Yesterday's clerk already took the name out, and one more sentence with it. Nobody gave a reason for the second cut.",
            hide: &["Who reported the plank"],
            keep: "Everything else in the file as received, including the warning in March.",
            lines: vec![
                head("Accident on the east pier"),
                when(0, 0, body("A passenger|reported a loose plank.")),
                when(0, 1, body("#0 Wilmer Oakes|reported a loose plank.")),
                when(
                    0,
                    1,
                    body("He had already warned|the harbour desk in March."),
                ),
                body("The pier was closed|on 2 June."),
                body("It opened again|on 11 June."),
            ],
            parts: vec![
                Part::Version {
                    note: "Yesterday's edit has no name in it. The file as received has the name and the sentence about March.",
                },
                Part::Save,
            ],
            secrets: vec![Secret {
                name: "Who reported it",
                terms: &["Oakes"],
            }],
            puzzle: Puzzle::None,
            label: false,
            barred: &[],
            lesson: "Saving changes can add the new version after the old one, in the same file. For release, write a new file, and check it rather than the one you worked in.",
        },
        Level {
            title: "Enclosures",
            story: "A reply about sick leave, with three attachments. The newspaper asked for the figures and for the statement.",
            hide: &["Which people were ill or gave statements"],
            keep: "Everything else in the letter, the monthly figures and the text of the statement.",
            lines: vec![
                head("Sick leave at the harbour"),
                body("You asked for|the monthly figures."),
                body("They are attached,|with one statement."),
                body("It was given by|#0 Oona Firth"),
                body("Sick leave doubled|when the night shift began."),
            ],
            parts: vec![
                Part::Attachment {
                    name: "by-month.csv",
                    plain: "enclosure-1.csv",
                    body: "month,days\nMarch,11\nApril,12\nMay,25",
                    needed: Some(
                        "The newspaper asked for the monthly figures, and they name nobody.",
                    ),
                },
                Part::Attachment {
                    name: "by-person.csv",
                    plain: "enclosure-2.csv",
                    body: "name,days\nOona Firth,14\nDag Ellery,11",
                    needed: None,
                },
                Part::Attachment {
                    name: "statement-firth.txt",
                    plain: "enclosure-3.txt",
                    body: "I was asked to work nights for six weeks.\nI said yes once.",
                    needed: Some("The text of the statement was asked for, and it names nobody."),
                },
                Part::Save,
            ],
            secrets: vec![Secret {
                name: "Who was ill or gave a statement",
                terms: &["Firth", "Ellery"],
            }],
            puzzle: Puzzle::None,
            label: false,
            barred: &[],
            lesson: "Open each attachment, and read its name as well as its contents. A checker can tell you that a file is attached; whether it should be is your decision.",
        },
        Level {
            title: "Three inspectors",
            story: "One inspector passed the slipway as safe and one refused. The report may not say who did which.",
            hide: &["Who signed", "Who refused"],
            keep: "Everything else, including the list of inspectors on duty.",
            lines: vec![
                head("Slipway inspection"),
                body("On duty:|Bo Lim, Anselm Achterberg,"),
                body("and|Henrietta Vanterpool."),
                body("Passed as safe by|#0 Bo Lim"),
                body("Refused by|#1 Henrietta Vanterpool"),
                body("The slipway failed|nine days later."),
                body("Initials on the form:|#0 B. L."),
            ],
            parts: vec![],
            secrets: vec![
                Secret {
                    name: "Who signed",
                    terms: &["Bo Lim"],
                },
                Secret {
                    name: "Who refused",
                    terms: &["Vanterpool"],
                },
            ],
            puzzle: Puzzle::Width(&["Bo Lim", "Anselm Achterberg", "Henrietta Vanterpool"]),
            label: true,
            barred: &[],
            lesson: "A bar that fits the word tells its length. When the possible names are known, length can be enough. A label of one fixed size does not.",
        },
        Level {
            title: "The witness",
            story: "This time the name is already gone. But the harbour prints a staff list every year, and the other side has a copy.",
            hide: &["Who the witness is: at least three people on the staff list must fit"],
            keep: "The title, the night shift, because the complaint is about it, and all text that is not a fact about the witness. Of the four facts (work, home, start, shift) you may hide two at most.",
            lines: vec![
                head("Complaint about the night shift"),
                body("The witness works|?3 on the night shift"),
                body("as|?0 a pilot"),
                body("The witness started|?1 in 2009"),
                body("and comes in from|?2 Olden"),
                body("Two boats were sent out|in fog."),
                body("The last bus|?2 to Olden|had already left."),
            ],
            parts: vec![
                Part::Property {
                    key: "Title",
                    value: "Night shift complaint",
                    needed: Some("The archive lists the file by its title."),
                },
                Part::Property {
                    key: "Subject",
                    value: "Interview in Olden",
                    needed: None,
                },
            ],
            secrets: vec![],
            puzzle: Puzzle::Register {
                columns: &["Name", "Work", "Lives in", "Since", "Shift"],
                rows: &[
                    ["A. Fenn", "pilot", "Skarn", "2009", "night"],
                    ["J. Reed", "pilot", "Skarn", "2014", "day"],
                    ["M. Holt", "pilot", "Olden", "2009", "night"],
                    ["P. Lund", "crane", "Skarn", "2014", "night"],
                    ["R. Vane", "crane", "Olden", "2014", "night"],
                    ["T. Marsh", "pilot", "Skarn", "2017", "night"],
                    ["I. Brandt", "crane", "Olden", "2009", "day"],
                ],
                facts: &[
                    ("a pilot", 1, "pilot"),
                    ("started in 2009", 3, "2009"),
                    ("lives in Olden", 2, "Olden"),
                    ("on the night shift", 4, "night"),
                ],
                at_least: 3,
                may_hide: 2,
            },
            label: true,
            barred: &[],
            lesson: "pdfleak cannot find this leak, because the file alone does not show it. Ask what the reader already has, put it next to your page, and count how many people still fit.",
        },
    ]
}
