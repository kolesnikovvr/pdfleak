//! Replacement and alternative texts: read aloud and copied out, but not shown.
use crate::Report;
use crate::report::Kind;
use crate::scan::Seen;
use lopdf::{Dictionary, Document, Object, ObjectId, decode_text_string};
use std::collections::{HashMap, HashSet};

/// Structure types whose content is text, so that a description should match it.
const TEXT: &[&[u8]] = &[
    b"P",
    b"Span",
    b"H",
    b"H1",
    b"H2",
    b"H3",
    b"H4",
    b"H5",
    b"H6",
    b"LI",
    b"LBody",
    b"Lbl",
    b"TD",
    b"TH",
    b"Quote",
    b"BlockQuote",
    b"NonStruct",
];

/// Lower-case words; ligatures are taken apart, because fonts often use them.
fn words(text: &str) -> Vec<String> {
    let mut plain = String::new();
    for c in text.chars() {
        match c {
            '\u{FB00}' => plain.push_str("ff"),
            '\u{FB01}' => plain.push_str("fi"),
            '\u{FB02}' => plain.push_str("fl"),
            '\u{FB03}' => plain.push_str("ffi"),
            '\u{FB04}' => plain.push_str("ffl"),
            '\u{00AD}' => {}
            c => plain.extend(c.to_lowercase()),
        }
    }
    plain
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

struct Shown {
    words: HashSet<String>,
    /// Per page, without any spaces: kerning can split words.
    pages: Vec<String>,
}

impl Shown {
    /// Whether the text says something that is not visible.
    fn lacks(&self, text: &str, page: Option<usize>, inner: &str) -> bool {
        // Characters the file does not explain cannot be compared.
        if inner.contains('\u{FFFD}') {
            return false;
        }
        let page = page.and_then(|p| self.pages.get(p.checked_sub(1)?));
        let missing: usize = words(text)
            .iter()
            .filter(|w| !self.words.contains(*w) && !page.is_some_and(|p| p.contains(w.as_str())))
            .map(|w| w.chars().count())
            .sum();
        let stands_for = inner.chars().filter(|c| !c.is_whitespace()).count();
        // Ligatures, symbols and formulas are replaced by slightly longer texts all the time.
        missing >= 3 && (stands_for == 0 || missing > 2 * stands_for + 4)
    }
}

pub fn check(doc: &Document, ids: &[ObjectId], seen: &[Seen], report: &mut Report) {
    let shown = Shown {
        words: seen.iter().flat_map(|s| words(&s.visible)).collect(),
        pages: seen.iter().map(|s| words(&s.visible).concat()).collect(),
    };
    for (i, page) in seen.iter().enumerate() {
        for s in &page.spoken {
            if shown.lacks(&s.text, Some(i + 1), &s.inner) {
                let detail = "replacement text (ActualText) that is not visible";
                report.push(Some(i + 1), Kind::HiddenDescription, &s.text, detail);
            }
        }
    }

    let numbers: HashMap<ObjectId, usize> =
        ids.iter().enumerate().map(|(i, id)| (*id, i + 1)).collect();
    for object in doc.objects.values() {
        let mut stack = vec![object];
        while let Some(o) = stack.pop() {
            match o {
                Object::Array(items) => stack.extend(items),
                Object::Dictionary(d) => {
                    if d.has(b"S") && (d.has(b"Alt") || d.has(b"ActualText")) {
                        element(doc, d, &numbers, seen, &shown, report);
                    }
                    stack.extend(d.iter().map(|(_, v)| v));
                }
                _ => {}
            }
        }
    }
}

fn element(
    doc: &Document,
    dict: &Dictionary,
    numbers: &HashMap<ObjectId, usize>,
    seen: &[Seen],
    shown: &Shown,
    report: &mut Report,
) {
    let mut kids = Vec::new();
    let mut page = own_page(dict, numbers);
    marks(doc, dict, 0, &mut kids, &mut page, numbers);
    let mut node = dict;
    for _ in 0..16 {
        let parent = node.get_deref(b"P", doc).and_then(Object::as_dict);
        match (page, parent) {
            (None, Ok(parent)) => {
                node = parent;
                page = own_page(node, numbers);
            }
            _ => break,
        }
    }
    let marked = page.and_then(|p| seen.get(p - 1)).map(|s| &s.marked);
    let inner: String = kids
        .iter()
        .filter_map(|k| marked?.get(k))
        .map(String::as_str)
        .collect();
    let string = |key: &[u8]| {
        dict.get_deref(key, doc)
            .ok()
            .and_then(|t| decode_text_string(t).ok())
            .filter(|t| shown.lacks(t, page, &inner))
    };
    if let Some(text) = string(b"ActualText") {
        let detail = "replacement text (ActualText) that is not visible";
        report.push(page, Kind::HiddenDescription, text, detail);
    }
    if let Some(text) = string(b"Alt") {
        let role = dict.get_deref(b"S", doc).and_then(Object::as_name);
        if role.is_ok_and(|r| TEXT.contains(&r)) {
            let detail = "a description of ordinary text that says something else";
            report.push(page, Kind::HiddenDescription, text, detail);
        } else {
            report.push(page, Kind::AlternativeText, text, "alternative text");
        }
    }
}

fn own_page(dict: &Dictionary, numbers: &HashMap<ObjectId, usize>) -> Option<usize> {
    let id = dict.get(b"Pg").ok()?.as_reference().ok()?;
    numbers.get(&id).copied()
}

/// Marked-content numbers below an element.
fn marks(
    doc: &Document,
    dict: &Dictionary,
    depth: usize,
    out: &mut Vec<i64>,
    page: &mut Option<usize>,
    numbers: &HashMap<ObjectId, usize>,
) {
    let Ok(kids) = dict.get_deref(b"K", doc) else {
        return;
    };
    let list = match kids {
        Object::Array(items) => items.as_slice(),
        one => std::slice::from_ref(one),
    };
    for kid in list {
        if out.len() > 500 || depth > 8 {
            return;
        }
        match doc.dereference(kid) {
            Ok((_, Object::Integer(n))) => out.push(*n),
            Ok((_, Object::Dictionary(d))) => {
                *page = page.or_else(|| own_page(d, numbers));
                if let Ok(n) = d.get(b"MCID").and_then(Object::as_i64) {
                    out.push(n);
                } else {
                    marks(doc, d, depth + 1, out, page, numbers);
                }
            }
            _ => {}
        }
    }
}
