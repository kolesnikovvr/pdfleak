//! Looks for text and data left in a PDF that the sender probably meant to hide.
//!
//! Everything happens in memory; nothing is written and nothing is sent.
mod clock;
mod font;
mod geom;
mod lexer;
mod metadata;
pub mod output;
mod report;
mod scan;
mod spoken;
mod std_widths;
#[cfg(target_arch = "wasm32")]
pub mod web;

use clock::Instant;
use lopdf::xref::{XrefEntry, XrefRecovery};
use lopdf::{Dictionary, Document, LoadOptions, Object, ObjectId, decode_text_string};
pub use report::{Area, Finding, Kind, Report, Severity, Sketch, page_list};
use scan::{Budget, Seen, scan_page};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

const MAX_PAGES: usize = 5000;
const MAX_REVISIONS: usize = 10;
const MAX_HITS_PER_PAGE: usize = 2000;
const MAX_SKETCHES: usize = 200;

#[derive(Debug, Clone)]
pub struct Limits {
    pub time: Duration,
    /// Operators in page contents.
    pub operations: usize,
    /// Decompressed size of one stream, and of all streams together.
    pub stream_bytes: usize,
    pub total_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            time: Duration::from_secs(60),
            operations: 20_000_000,
            stream_bytes: 64 << 20,
            total_bytes: 1 << 30,
        }
    }
}

thread_local! {
    /// Bytes that object streams may still expand to, and whether that was not enough.
    static EXPANSION: Cell<(usize, bool)> = const { Cell::new((0, false)) };
}

/// lopdf limits each object stream, but not all of them together, and a parsed object takes many
/// times the memory of its text. It calls this filter before it expands an object stream.
fn admit(id: ObjectId, object: &mut Object) -> Option<(ObjectId, Object)> {
    let Object::Stream(stream) = object else {
        return Some((id, object.clone()));
    };
    if stream.dict.has_type(b"ObjStm") {
        let (left, _) = EXPANSION.get();
        match stream.get_plain_content_with_limit(left) {
            Ok(data) => EXPANSION.set((left - data.len().min(left), false)),
            Err(_) => {
                EXPANSION.set((0, true));
                return None;
            }
        }
    }
    // For streams, lopdf only asks whether to keep them.
    Some((id, Object::Null))
}

/// The document, and whether parts of it were left out because they expand too much.
fn load(data: &[u8], limits: &Limits) -> lopdf::Result<(Document, bool)> {
    let allowance = (4 << 20) + data.len().saturating_mul(8);
    let allowance = allowance.min(limits.stream_bytes);
    let mut options = LoadOptions::with_filter(admit);
    options.max_decompressed_size = Some(allowance);
    EXPANSION.set((allowance, false));
    let doc = Document::load_mem_with_options(data, options.clone())?;
    let cut = EXPANSION.get().1;
    if cut || doc.page_iter().next().is_some() {
        return Ok((doc, cut));
    }
    // With a filter, lopdf does not rebuild an unusable page tree by itself.
    options.force_reconstruct = true;
    EXPANSION.set((allowance, false));
    match Document::load_mem_with_options(data, options) {
        Ok(rebuilt) if rebuilt.page_iter().next().is_some() => Ok((rebuilt, EXPANSION.get().1)),
        _ => Ok((doc, false)),
    }
}

/// Check one PDF held in memory.
pub fn check(data: &[u8], limits: &Limits) -> Report {
    inspect(data, limits, None)
}

/// The same check, with drawings of the first page and of pages where something was found.
pub fn check_with_sketches(data: &[u8], limits: &Limits) -> (Report, Vec<Sketch>) {
    let mut sketches = Vec::new();
    let report = inspect(data, limits, Some(&mut sketches));
    (report, sketches)
}

fn inspect(data: &[u8], limits: &Limits, sketches: Option<&mut Vec<Sketch>>) -> Report {
    let start = Instant::now();
    let (doc, cut) = match load(data, limits) {
        Ok(loaded) => loaded,
        Err(error) => return Report::not_checked(format!("the file could not be read: {error}")),
    };
    // lopdf's own test misses an encryption dictionary that is written into the trailer.
    if doc.trailer.has(b"Encrypt") || doc.is_encrypted() || doc.was_encrypted() {
        return Report::not_checked("the file is encrypted or has usage restrictions");
    }
    let mut budget = Budget {
        deadline: start + limits.time,
        ops: limits.operations,
        bytes: limits.total_bytes,
        stream_limit: limits.stream_bytes,
        gaps: BTreeMap::new(),
    };
    let mut report = Report::default();
    if doc.xref_recovery == Some(XrefRecovery::Reconstructed) {
        budget.gap("the file is damaged and was read by guessing its structure");
    }

    if doc.xref_recovery != Some(XrefRecovery::Reconstructed) && has_unread_end(data) {
        budget.gap(
            "there is unread data after the end of the document, perhaps an unfinished update",
        );
    }
    if cut {
        budget.gap("parts of the file expand to an unreasonable size and were skipped");
    }
    let text = check_pages(&doc, &mut budget, &mut report, sketches);
    check_catalog(&doc, &mut budget);
    metadata::check(&doc, &mut budget, &mut report);
    check_objects(&doc, &mut budget, &mut report);
    check_revisions(data, &doc, &text, limits, &mut budget, &mut report);
    report.items.sort_by_key(|f| (f.kind, f.page));
    report.gaps = budget
        .gaps
        .into_iter()
        .map(|(reason, pages)| {
            if pages.is_empty() {
                reason
            } else {
                format!("{}: {reason}", page_list(&pages))
            }
        })
        .collect();
    report
}

/// Whether anything but padding follows the last end marker. lopdf reads the file from that marker
/// backwards, so an update that was cut off before its own marker is ignored without an error.
fn has_unread_end(data: &[u8]) -> bool {
    const EOF: &[u8] = b"%%EOF";
    let marker = data.windows(EOF.len()).rposition(|w| w == EOF);
    marker.is_some_and(|at| {
        let rest = &data[at + EOF.len()..];
        rest.iter().any(|c| !b" \t\n\r\0\x0C".contains(c))
    })
}

/// Page ids in order, with notes about pages that cannot be reached.
fn page_ids(doc: &Document, budget: &mut Budget) -> Vec<ObjectId> {
    let ids: Vec<_> = doc.page_iter().take(MAX_PAGES + 1).collect();
    let declared = doc
        .catalog()
        .and_then(|c| c.get_deref(b"Pages", doc))
        .and_then(Object::as_dict)
        .and_then(|p| p.get_deref(b"Count", doc))
        .and_then(Object::as_i64);
    if ids.is_empty() {
        budget.gap("no pages were found");
    } else if ids.len() > MAX_PAGES {
        budget.gap(format!("only the first {MAX_PAGES} pages were checked"));
    } else if declared.is_ok_and(|n| n != ids.len() as i64) {
        budget.gap("the number of pages found differs from the number the file declares");
    }
    ids.into_iter().take(MAX_PAGES).collect()
}

/// Reports what is on the pages and returns their whole text.
fn check_pages(
    doc: &Document,
    budget: &mut Budget,
    report: &mut Report,
    mut sketches: Option<&mut Vec<Sketch>>,
) -> String {
    let mut all = String::new();
    let ids = page_ids(doc, budget);
    let mut pages: Vec<Seen> = Vec::with_capacity(ids.len());
    for (i, id) in ids.iter().enumerate() {
        let number = i + 1;
        let page = scan_page(doc, *id, number, budget);
        let (mut seen, views) = page.look(number, budget);
        if let Some(list) = sketches.as_deref_mut()
            && list.len() < MAX_SKETCHES
            && (number == 1 || !seen.hits.is_empty())
        {
            list.push(page.sketch(number, &views));
        }
        if seen.hits.len() > MAX_HITS_PER_PAGE {
            budget.gap_on(number, "more findings than can be listed");
        }
        for hit in seen.hits.drain(..).take(MAX_HITS_PER_PAGE) {
            report.push_at(Some(number), hit.kind, hit.text, hit.detail, hit.areas);
        }
        all.push_str(&page.text());
        all.push('\n');
        pages.push(seen);
        report.pages = number;
    }
    spoken::check(doc, &ids, &pages, report);
    all
}

/// Features that change what is shown but are not evaluated.
fn check_catalog(doc: &Document, budget: &mut Budget) {
    let Ok(catalog) = doc.catalog() else { return };
    let dict =
        |d: &Dictionary, key: &[u8]| d.get_deref(key, doc).and_then(Object::as_dict).cloned();
    if dict(catalog, b"AcroForm").is_ok_and(|f| f.has(b"XFA")) {
        budget.gap("the file contains an XFA form, which is not checked");
    }
    if let Ok(config) = dict(catalog, b"OCProperties").and_then(|o| dict(&o, b"D")) {
        let off = config
            .get_deref(b"OFF", doc)
            .and_then(Object::as_array)
            .is_ok_and(|a| !a.is_empty());
        let base = config
            .get_deref(b"BaseState", doc)
            .and_then(Object::as_name);
        if off || matches!(base, Ok(b"OFF")) {
            budget.gap("the file has layers that are switched off; they are checked as if visible");
        }
    }
}

/// Looks at every object for attachments and for references that lead nowhere.
fn check_objects(doc: &Document, budget: &mut Budget, report: &mut Report) {
    let mut specs: Vec<&Dictionary> = Vec::new();
    let mut lost = 0usize;
    let mut used: HashSet<ObjectId> = HashSet::new();
    for object in doc.objects.values() {
        let mut stack = vec![object];
        while let Some(o) = stack.pop() {
            let dict = match o {
                Object::Array(items) => {
                    stack.extend(items);
                    continue;
                }
                Object::Reference(id) => {
                    let listed = matches!(
                        doc.reference_table.get(id.0),
                        Some(XrefEntry::Normal { .. } | XrefEntry::Compressed { .. })
                    );
                    lost += usize::from(listed && !doc.has_object(*id));
                    used.insert(*id);
                    continue;
                }
                Object::Dictionary(d) => d,
                Object::Stream(s) => &s.dict,
                _ => continue,
            };
            if dict.has(b"EF") {
                specs.push(dict);
            }
            stack.extend(dict.iter().map(|(_, v)| v));
        }
    }
    if lost > 0 {
        budget.gap(format!(
            "{lost} references lead to objects that could not be read"
        ));
    }
    let mut seen = HashSet::new();
    let mut claimed: HashSet<ObjectId> = HashSet::new();
    for spec in specs {
        let file = spec
            .get_deref(b"EF", doc)
            .and_then(Object::as_dict)
            .ok()
            .and_then(|ef| {
                claimed.extend(ef.iter().filter_map(|(_, v)| v.as_reference().ok()));
                ef.get(b"UF").or_else(|_| ef.get(b"F")).ok()
            });
        let id = file.and_then(|f| f.as_reference().ok());
        if id.is_some() && !seen.insert(id) {
            continue;
        }
        let name = [b"UF".as_slice(), b"F"]
            .iter()
            .filter_map(|k| spec.get_deref(k, doc).ok())
            .find_map(|n| decode_text_string(n).ok())
            .unwrap_or_else(|| "(no name)".into());
        report.push(None, Kind::Attachment, name, "a file inside the PDF");
    }
    // Form data in XML (XFA) uses the same stream type; check_catalog reports it.
    claimed.extend(xfa_parts(doc));
    let (mut loose, mut plain) = (0, 0);
    for (id, object) in &doc.objects {
        let embedded = object
            .as_stream()
            .is_ok_and(|s| s.dict.has_type(b"EmbeddedFile"));
        if embedded && !claimed.contains(id) {
            *(if used.contains(id) {
                &mut plain
            } else {
                &mut loose
            }) += 1;
        }
    }
    for (count, detail) in [
        (plain, "file data without a file name"),
        (loose, "file data that nothing refers to any more"),
    ] {
        if count > 0 {
            report.push(None, Kind::Attachment, format!("{count} unnamed"), detail);
        }
    }
}

fn xfa_parts(doc: &Document) -> Vec<ObjectId> {
    let form = doc
        .catalog()
        .and_then(|c| c.get_deref(b"AcroForm", doc))
        .and_then(Object::as_dict);
    let Ok(xfa) = form.and_then(|f| f.get(b"XFA")) else {
        return Vec::new();
    };
    let mut parts: Vec<ObjectId> = xfa.as_reference().into_iter().collect();
    if let Ok((_, Object::Array(items))) = doc.dereference(xfa) {
        parts.extend(items.iter().filter_map(|i| i.as_reference().ok()));
    }
    parts
}

/// Finds versions of the file from before an incremental update.
fn check_revisions(
    data: &[u8],
    doc: &Document,
    text: &str,
    limits: &Limits,
    budget: &mut Budget,
    report: &mut Report,
) {
    const EOF: &[u8] = b"%%EOF";
    let ends: Vec<usize> = data
        .windows(EOF.len())
        .enumerate()
        .filter(|(_, w)| *w == EOF)
        .map(|(i, _)| i + EOF.len())
        .collect();
    let rebuilt = doc.xref_recovery == Some(XrefRecovery::Reconstructed);
    let count = doc.revision_count();
    if count < 2 && !(rebuilt && ends.len() > 1) {
        return;
    }
    let mut left: HashMap<&str, usize> = HashMap::new();
    for word in text.split_whitespace() {
        *left.entry(word).or_default() += 1;
    }
    let mut removed: Vec<String> = Vec::new();
    let mut known: HashSet<String> = HashSet::new();
    let (mut read, mut empty, mut tried, mut last) = (0, 0, 0, count);
    let mut newer = data.len();
    for end in ends.iter().rev().skip(1) {
        tried += 1;
        if read == MAX_REVISIONS || tried > 50 || Instant::now() > budget.deadline {
            budget.gap("not all earlier versions were compared");
            break;
        }
        let Ok((old, _)) = load(&data[..*end], limits) else {
            continue;
        };
        // An end marker inside an attachment, or the first half of a linearized file.
        if old.xref_recovery.is_some() || old.revision_count() >= last {
            continue;
        }
        last = old.revision_count();
        read += 1;
        // Word appends a second cross-reference table to every file, without any new object.
        let update = &data[*end..newer];
        newer = *end;
        if !update.windows(4).any(|w| w == b" obj") {
            empty += 1;
            continue;
        }
        // Problems inside old versions do not make the current one unchecked.
        let gaps = std::mem::take(&mut budget.gaps);
        let mut old_text = String::new();
        for (i, id) in page_ids(&old, budget).into_iter().enumerate() {
            old_text.push_str(&scan_page(&old, id, i + 1, budget).text());
            old_text.push('\n');
        }
        budget.gaps = gaps;
        let mut now = left.clone();
        let gone: Vec<&str> = old_text
            .split_whitespace()
            .filter(|w| match now.get_mut(w) {
                Some(n) if *n > 0 => {
                    *n -= 1;
                    false
                }
                _ => true,
            })
            .collect();
        if !gone.is_empty() && known.insert(gone.join(" ")) {
            removed.push(gone.join(" "));
        }
    }
    if !rebuilt && empty == count - 1 {
        return;
    }
    let versions = if rebuilt {
        "earlier versions of the document may be".to_string()
    } else {
        format!(
            "{} earlier version(s) of the document are",
            count - 1 - empty
        )
    };
    if removed.is_empty() {
        let compared = if read > 0 {
            "no removed page text was found by comparison"
        } else {
            "they could not be compared"
        };
        report.push(
            None,
            Kind::EarlierRevision,
            String::new(),
            format!("{versions} still in the file; {compared}"),
        );
    }
    for text in removed {
        report.push(
            None,
            Kind::EarlierRevision,
            text,
            format!("{versions} still in the file, with text that is no longer on the pages"),
        );
    }
}
