//! Document information and XMP.
use crate::Report;
use crate::report::Kind;
use crate::scan::Budget;
use lopdf::{Document, Object, decode_text_string};
use std::collections::BTreeSet;

/// Properties about people, organisations and places. Everything else is only a note.
const PERSONAL: &[&str] = &[
    "Author",
    "Author position",
    "Caption writer",
    "City",
    "Comments",
    "Company",
    "Contributor",
    "GPS latitude",
    "GPS longitude",
    "LastModifiedBy",
    "LastSavedBy",
    "Manager",
    "Nickname",
    "Owner",
];

fn kind(key: &str, text: &str) -> Kind {
    // Folders of a user account usually contain a name.
    let text = text.to_lowercase().replace('\\', "/");
    let home = ["/users/", "/home/", "/documents and settings/"]
        .iter()
        .any(|p| text.contains(p));
    if home || PERSONAL.iter().any(|p| p.eq_ignore_ascii_case(key)) {
        Kind::PersonalMetadata
    } else {
        Kind::Metadata
    }
}

/// XMP properties that tend to name people, places or files.
const XMP: &[(&str, &str)] = &[
    ("dc:creator", "Author"),
    ("dc:title", "Title"),
    ("dc:description", "Subject"),
    ("dc:subject", "Keywords"),
    ("dc:contributor", "Contributor"),
    ("dc:publisher", "Publisher"),
    ("dc:rights", "Rights"),
    ("pdf:Keywords", "Keywords"),
    ("pdf:Author", "Author"),
    ("photoshop:AuthorsPosition", "Author position"),
    ("photoshop:CaptionWriter", "Caption writer"),
    ("photoshop:City", "City"),
    ("xmpRights:Owner", "Owner"),
    ("xmp:Nickname", "Nickname"),
    ("stRef:filePath", "Source file"),
    ("pdfx:Company", "Company"),
    ("pdfx:Manager", "Manager"),
    ("exif:GPSLatitude", "GPS latitude"),
    ("exif:GPSLongitude", "GPS longitude"),
];

pub fn check(doc: &Document, budget: &mut Budget, report: &mut Report) {
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let info = doc
        .trailer
        .get_deref(b"Info", doc)
        .and_then(Object::as_dict);
    if let Ok(info) = info {
        for (key, value) in info.iter() {
            let key = String::from_utf8_lossy(key).into_owned();
            let Ok((_, value)) = doc.dereference(value) else {
                budget.gap("part of the document information could not be read");
                continue;
            };
            let text = match value {
                Object::String(bytes, _) => decode_text_string(value)
                    .unwrap_or_else(|_| String::from_utf8_lossy(bytes).into_owned()),
                Object::Name(name) => String::from_utf8_lossy(name).into_owned(),
                _ => continue,
            };
            let text = text.trim().to_string();
            if text.is_empty() {
                continue;
            }
            add(&mut seen, report, &key, text, "document information");
        }
    } else if doc.trailer.has(b"Info") {
        budget.gap("the document information could not be read");
    }

    for object in doc.objects.values() {
        let Object::Stream(stream) = object else {
            continue;
        };
        if !stream.dict.has_type(b"Metadata") {
            continue;
        }
        let Some(data) = budget.decode(stream, None) else {
            continue;
        };
        let xml = text_of(&data);
        for (tag, label) in XMP {
            for value in values(&xml, tag) {
                add(&mut seen, report, label, value, "XMP metadata");
            }
        }
    }
}

fn add(
    seen: &mut BTreeSet<(String, String)>,
    report: &mut Report,
    key: &str,
    text: String,
    place: &str,
) {
    if seen.len() < 200 && seen.insert((key.to_string(), text.clone())) {
        report.push(None, kind(key, &text), format!("{key}: {text}"), place);
    }
}

fn text_of(data: &[u8]) -> String {
    let wide = |little: bool| {
        let units: Vec<u16> = data[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if little {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match data {
        [0xFE, 0xFF, ..] => wide(false),
        [0xFF, 0xFE, ..] => wide(true),
        _ => String::from_utf8_lossy(data).into_owned(),
    }
}

/// Values of a property written as an element or as an attribute.
fn values(xml: &str, tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut rest = xml;
    while let Some(at) = rest.find(&open) {
        rest = &rest[at + open.len()..];
        if !rest.starts_with(['>', ' ', '\n', '\r', '\t']) {
            continue;
        }
        let Some(body) = rest.find('>') else { break };
        if rest[..body].ends_with('/') {
            continue;
        }
        let end = rest.find(&close).unwrap_or(rest.len());
        if end > body {
            // Lists hold one element per value; drop the tags and keep the text between them.
            let mut text = &rest[body + 1..end];
            while !text.is_empty() {
                let stop = text.find('<').unwrap_or(text.len());
                push(&mut out, &text[..stop]);
                text = match text[stop..].find('>') {
                    Some(i) => &text[stop + i + 1..],
                    None => "",
                };
            }
            rest = &rest[end..];
        }
    }
    let attribute = format!(" {tag}=");
    let mut rest = xml;
    while let Some(at) = rest.find(&attribute) {
        rest = &rest[at + attribute.len()..];
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            continue;
        };
        rest = &rest[1..];
        let end = rest.find(quote).unwrap_or(rest.len());
        push(&mut out, &rest[..end]);
        rest = &rest[end..];
    }
    out
}

fn push(out: &mut Vec<String>, raw: &str) {
    let text = raw
        .trim()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    if !text.is_empty() && out.len() < 100 {
        out.push(text);
    }
}
