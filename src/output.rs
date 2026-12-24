//! The report as text and as JSON, shared by the command line and the web page.
use crate::report::{Area, Sketch};
use crate::{Finding, Kind, Report, Severity, page_list};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MAX_SNIPPET: usize = 120;

/// Characters that could move the cursor, change colours or reorder text.
fn unsafe_to_print(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{061C}')
}

pub fn clean(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if unsafe_to_print(c) {
            out.push_str(&format!("\\u{{{:X}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

fn snippet(text: &str) -> String {
    let short: String = text.chars().take(MAX_SNIPPET).collect();
    let more = if short.len() < text.len() { "..." } else { "" };
    format!("{}{more}", clean(&short))
}

/// Equal items; text and detail are those of the first one.
struct Group<'a> {
    text: &'a str,
    detail: &'a str,
    pages: BTreeSet<usize>,
    items: Vec<&'a Finding>,
}

impl Group<'_> {
    /// "page 2, 3 times", or nothing.
    fn place(&self) -> String {
        let mut place = Vec::new();
        if !self.pages.is_empty() {
            place.push(page_list(&self.pages));
        }
        if self.items.len() > 1 {
            place.push(format!("{} times", self.items.len()));
        }
        place.join(", ")
    }
}

fn group<'a>(items: &[&'a Finding]) -> Vec<Group<'a>> {
    let mut places: BTreeMap<(String, &str), usize> = BTreeMap::new();
    let mut groups: Vec<Group> = Vec::new();
    for f in items {
        let mut key = f.text.clone();
        // Printing marks outside the page differ only in page numbers and times.
        if f.kind == Kind::TextOutsidePage {
            key.retain(|c| !c.is_ascii_digit());
        }
        let at = *places.entry((key, &f.detail)).or_insert_with(|| {
            groups.push(Group {
                text: &f.text,
                detail: &f.detail,
                pages: BTreeSet::new(),
                items: Vec::new(),
            });
            groups.len() - 1
        });
        groups[at].pages.extend(f.page);
        groups[at].items.push(f);
    }
    groups
}

fn by_kind(report: &Report) -> BTreeMap<Kind, Vec<&Finding>> {
    let mut kinds: BTreeMap<Kind, Vec<&Finding>> = BTreeMap::new();
    for f in &report.items {
        kinds.entry(f.kind).or_default().push(f);
    }
    kinds
}

pub fn as_text(name: &str, report: &Report) -> String {
    let mut out = format!("{}\n", clean(name));
    let kinds = by_kind(report);
    let mut noted = false;
    for (kind, items) in &kinds {
        let note = kind.severity() == Severity::Note;
        if note && !noted {
            out.push_str("\nNotes (not counted as problems)\n");
            noted = true;
        }
        let shift = if note { "  " } else { "" };
        let most = if note { 8 } else { 20 };
        let groups = group(items);
        let lead = if note { "" } else { "\n" };
        out.push_str(&format!("{lead}{shift}{}\n", kind.heading()));
        for g in groups.iter().take(most) {
            let (text, detail) = (g.text, g.detail);
            let mut place = g.place();
            if !place.is_empty() {
                place.push_str(": ");
            }
            let quoted = match (text.is_empty(), kind) {
                (true, _) => String::new(),
                (false, Kind::Metadata | Kind::PersonalMetadata) => snippet(text),
                _ => format!("\"{}\"", snippet(text)),
            };
            out.push_str(&format!("{shift}  {place}{quoted}"));
            // The same explanation for a whole list is only needed once.
            if !detail.is_empty() && !matches!(kind, Kind::Metadata | Kind::PersonalMetadata) {
                let dash = if quoted.is_empty() { "" } else { " - " };
                out.push_str(&format!("{dash}{}", clean(detail)));
            }
            out.push('\n');
        }
        if groups.len() > most {
            let more = groups.len() - most;
            out.push_str(&format!("{shift}  ... and {more} more; --json lists all\n"));
        }
    }
    if !report.gaps.is_empty() {
        out.push_str("\nNot fully checked\n");
        for gap in report.gaps.iter().take(20) {
            out.push_str(&format!("  {}\n", clean(gap)));
        }
        if report.gaps.len() > 20 {
            let more = report.gaps.len() - 20;
            out.push_str(&format!("  ... and {more} more; --json lists all\n"));
        }
    }
    let found = report.findings().count();
    let unread = if report.gaps.is_empty() {
        ""
    } else {
        " Not everything was checked."
    };
    out.push_str(&match (found, report.gaps.is_empty()) {
        (0, true) => format!(
            "\nResult: no listed problems found on {} page(s). Pictures and outlines are not read; see the README.\n",
            report.pages
        ),
        (0, false) => {
            "\nResult: nothing found, but the file could not be checked completely.\n".into()
        }
        (n, _) => {
            let pages: BTreeSet<_> = report.findings().filter_map(|f| f.page).collect();
            let place = if pages.is_empty() {
                String::new()
            } else {
                format!(", on {} of {} page(s)", pages.len(), report.pages)
            };
            format!("\nResult: {n} finding(s){place}.{unread}\n")
        }
    });
    out
}

pub fn as_json(name: &str, report: &Report) -> String {
    let status = match (report.gaps.is_empty(), report.pages) {
        (true, _) => "complete",
        (false, 0) => "not_checked",
        (false, _) => "partial",
    };
    let item = |f: &Finding| {
        json!({
            "page": f.page,
            "kind": f.kind.name(),
            "severity": f.kind.severity().name(),
            "text": f.text,
            "detail": f.detail,
        })
    };
    let value = json!({
        "file": name,
        "checked": status,
        "exit_code": report.exit_code(),
        "pages": report.pages,
        "findings": report.findings().map(item).collect::<Vec<_>>(),
        "notes": report.notes().map(item).collect::<Vec<_>>(),
        "not_checked": report.gaps,
    });
    let text = serde_json::to_string_pretty(&value).unwrap_or_default();
    // serde_json escapes only the ASCII control characters.
    let mut out = String::new();
    for c in text.chars() {
        if c != '\n' && unsafe_to_print(c) {
            out.push_str(&format!("\\u{:04x}", c as u32));
        } else {
            out.push(c);
        }
    }
    out.push('\n');
    out
}

/// Groups per kind and areas per group that the web page receives.
const MAX_GROUPS: usize = 500;
const MAX_AREAS: usize = 100;
const MAX_FULL: usize = 20_000;

fn corners(points: &[(f64, f64)]) -> Value {
    let round = |v: f64| (v * 10.0).round() / 10.0;
    points
        .iter()
        .flat_map(|(x, y)| [round(*x), round(*y)])
        .collect()
}

fn area(a: &Area, words: bool) -> Value {
    let text = if words {
        snippet(&a.text)
    } else {
        String::new()
    };
    json!({ "quad": corners(&a.quad), "text": text })
}

/// What the web page shows: the groups of the text report, and drawings of some pages.
/// `words` adds the visible words to the drawings.
pub fn as_view(report: &Report, sketches: &[Sketch], words: bool) -> String {
    let group_view = |g: &Group| {
        let areas = g.items.iter().flat_map(|f| {
            f.areas.iter().map(|a| {
                let mut v = area(a, true);
                v["page"] = json!(f.page);
                v
            })
        });
        let short = snippet(g.text);
        let full: String = g.text.chars().take(MAX_FULL).collect();
        let longer = g.text.chars().nth(MAX_SNIPPET).is_some();
        json!({
            "text": short,
            "full": longer.then(|| clean(&full)),
            "cut": full.len() < g.text.len(),
            "detail": clean(g.detail),
            "place": g.place(),
            "areas": areas.take(MAX_AREAS).collect::<Vec<_>>(),
        })
    };
    let sections: Vec<Value> = by_kind(report)
        .iter()
        .map(|(kind, items)| {
            let groups = group(items);
            json!({
                "kind": kind.name(),
                "heading": kind.heading(),
                "severity": kind.severity().name(),
                "total": groups.len(),
                "groups": groups.iter().take(MAX_GROUPS).map(group_view).collect::<Vec<_>>(),
            })
        })
        .collect();
    let drawings: Vec<Value> = sketches
        .iter()
        .map(|s| {
            json!({
                "page": s.page,
                "view": corners(&s.view),
                "rotate": s.rotate,
                "bars": s.bars.iter().map(|b| corners(b)).collect::<Vec<_>>(),
                "lines": s.lines.iter().map(|l| area(l, words)).collect::<Vec<_>>(),
            })
        })
        .collect();
    let pages: BTreeSet<_> = report.findings().filter_map(|f| f.page).collect();
    json!({
        "pages": report.pages,
        "found": report.findings().count(),
        "found_pages": pages.len(),
        "not_checked": report.gaps.iter().map(|g| clean(g)).collect::<Vec<_>>(),
        "sections": sections,
        "sketches": drawings,
    })
    .to_string()
}
