//! Glyph widths and text decoding, as far as they are needed to place text on the page.
use crate::lexer::{Lexer, Op};
use crate::std_widths;
use lopdf::{Dictionary, Document, Encoding, Object};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub struct Font<'a> {
    /// Codes are two bytes long (composite fonts).
    pub two_byte: bool,
    widths: HashMap<u32, f64>,
    default_width: f64,
    standard: Option<&'static [u16; 95]>,
    /// Glyph height relative to an ordinary font; differs from 1 only for Type 3 fonts.
    pub height: f64,
    to_unicode: HashMap<u32, String>,
    encoding: Option<Encoding<'a>>,
    cache: RefCell<HashMap<u32, Rc<str>>>,
    /// Why positions or text may be wrong, if so.
    pub doubt: Option<&'static str>,
}

fn number(o: &Object) -> Option<f64> {
    o.as_float_f64().ok()
}

pub fn numbers(o: &Object, doc: &Document) -> Vec<f64> {
    let Ok(items) = o.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .take(64)
        .filter_map(|v| doc.dereference(v).ok())
        .filter_map(|(_, v)| number(v))
        .collect()
}

impl<'a> Font<'a> {
    pub fn load(dict: &'a Dictionary, doc: &'a Document, limit: usize) -> Self {
        let subtype = dict
            .get_deref(b"Subtype", doc)
            .and_then(Object::as_name)
            .unwrap_or(b"");
        let mut font = Font {
            two_byte: subtype == b"Type0",
            widths: HashMap::new(),
            default_width: 0.5,
            standard: None,
            height: 1.0,
            to_unicode: HashMap::new(),
            encoding: None,
            cache: RefCell::new(HashMap::new()),
            doubt: None,
        };
        if let Ok(stream) = dict
            .get_deref(b"ToUnicode", doc)
            .and_then(Object::as_stream)
            && let Ok(data) = stream.get_plain_content_with_limit(limit)
        {
            font.to_unicode = read_cmap(&data);
        }
        if font.two_byte {
            font.load_composite(dict, doc);
        } else {
            font.load_simple(dict, doc, subtype);
        }
        if let Ok(encoding) = dict.get_font_encoding_with_limit(doc, limit)
            && !(font.two_byte && matches!(encoding, Encoding::OneByteEncoding(_)))
        {
            font.encoding = Some(encoding);
        }
        font
    }

    fn load_simple(&mut self, dict: &Dictionary, doc: &Document, subtype: &[u8]) {
        let name = dict
            .get_deref(b"BaseFont", doc)
            .and_then(Object::as_name)
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .unwrap_or_default();
        let mut unit = 0.001;
        if subtype == b"Type3" {
            let matrix = dict
                .get_deref(b"FontMatrix", doc)
                .map(|m| numbers(m, doc))
                .unwrap_or_default();
            let bbox = dict
                .get_deref(b"FontBBox", doc)
                .map(|m| numbers(m, doc))
                .unwrap_or_default();
            if matrix.len() == 6 {
                unit = matrix[0];
                if bbox.len() == 4 && bbox[3] != bbox[1] {
                    self.height =
                        ((bbox[3] - bbox[1]).abs() * matrix[3].abs() / 0.9).clamp(0.01, 100.0);
                }
            }
        }
        if let Ok(widths) = dict.get_deref(b"Widths", doc).and_then(Object::as_array) {
            let first = dict
                .get_deref(b"FirstChar", doc)
                .and_then(Object::as_i64)
                .unwrap_or(0)
                .clamp(0, 255) as u32;
            for (code, width) in (first..256).zip(widths) {
                if let Some(w) = doc.dereference(width).ok().and_then(|(_, w)| number(w)) {
                    self.widths.insert(code, w * unit);
                }
            }
            self.default_width = dict
                .get_deref(b"FontDescriptor", doc)
                .and_then(Object::as_dict)
                .and_then(|d| d.get_deref(b"MissingWidth", doc))
                .ok()
                .and_then(number)
                .unwrap_or(0.0)
                * unit;
            return;
        }
        let bold = name.contains("Bold");
        if name.contains("Courier") {
            self.default_width = 0.6;
        } else if name.contains("Helvetica") || name.contains("Arial") {
            self.standard = Some(if bold {
                &std_widths::HELVETICA_BOLD
            } else {
                &std_widths::HELVETICA
            });
        } else if name.contains("Times") {
            self.standard = Some(if bold {
                &std_widths::TIMES_BOLD
            } else {
                &std_widths::TIMES_ROMAN
            });
        } else {
            self.doubt = Some("a font without glyph widths");
        }
    }

    fn load_composite(&mut self, dict: &Dictionary, doc: &Document) {
        self.default_width = 1.0;
        match dict.get_deref(b"Encoding", doc) {
            Ok(Object::Name(n)) if n == b"Identity-H" => {}
            Ok(Object::Name(n)) if n.ends_with(b"-V") => {
                self.doubt = Some("vertical writing");
            }
            _ => self.doubt = Some("a composite font with an encoding other than Identity-H"),
        }
        let descendant = dict
            .get_deref(b"DescendantFonts", doc)
            .and_then(Object::as_array)
            .ok()
            .and_then(|a| a.first())
            .and_then(|f| doc.dereference(f).ok())
            .and_then(|(_, f)| f.as_dict().ok());
        let Some(descendant) = descendant else {
            self.doubt = Some("a composite font without its description");
            return;
        };
        if let Some(w) = descendant.get_deref(b"DW", doc).ok().and_then(number) {
            self.default_width = w / 1000.0;
        }
        let Ok(items) = descendant.get_deref(b"W", doc).and_then(Object::as_array) else {
            return;
        };
        let mut pending: Vec<f64> = Vec::new();
        let mut written = 0usize;
        for item in items {
            if written > 500_000 {
                self.doubt = Some("a font with an oversized width table");
                break;
            }
            let Ok((_, item)) = doc.dereference(item) else {
                continue;
            };
            if let Ok(list) = item.as_array() {
                let first = pending.pop().unwrap_or(0.0).clamp(0.0, 65535.0) as u32;
                pending.clear();
                for (cid, w) in (first..=65535).zip(list) {
                    written += 1;
                    if let Some(w) = doc.dereference(w).ok().and_then(|(_, w)| number(w)) {
                        self.widths.insert(cid, w / 1000.0);
                    }
                }
            } else if let Some(v) = number(item) {
                pending.push(v);
                if let [a, b, w] = pending[..] {
                    for cid in a.clamp(0.0, 65535.0) as u32..=b.clamp(0.0, 65535.0) as u32 {
                        written += 1;
                        self.widths.insert(cid, w / 1000.0);
                    }
                    pending.clear();
                }
            }
        }
    }

    pub fn width(&self, code: u32) -> f64 {
        if let Some(w) = self.widths.get(&code) {
            return *w;
        }
        if let Some(table) = self.standard {
            return match code.checked_sub(32).and_then(|i| table.get(i as usize)) {
                Some(w) => f64::from(*w) / 1000.0,
                None => 0.556,
            };
        }
        self.default_width
    }

    /// The character for a code, or U+FFFD if the file does not say.
    pub fn decode(&self, code: u32) -> Rc<str> {
        if let Some(text) = self.cache.borrow().get(&code) {
            return text.clone();
        }
        let bytes = if self.two_byte {
            vec![(code >> 8) as u8, code as u8]
        } else {
            vec![code as u8]
        };
        let mapped = self.to_unicode.get(&code).filter(|t| !t.is_empty());
        let text: Rc<str> = match mapped {
            Some(text) => text.as_str().into(),
            None => self.decode_by_encoding(code, &bytes),
        };
        self.cache.borrow_mut().insert(code, text.clone());
        text
    }

    fn decode_by_encoding(&self, code: u32, bytes: &[u8]) -> Rc<str> {
        match self.encoding.as_ref().map(|e| e.bytes_to_string(bytes)) {
            Some(Ok(text)) if !text.is_empty() => text.chars().take(16).collect::<String>().into(),
            _ if !self.two_byte && (code == 32 || code == 160) => " ".into(),
            _ => "\u{FFFD}".into(),
        }
    }
}

/// Reads the character lists of a ToUnicode map. lopdf has a parser too, but it rejects maps
/// that differ slightly from the usual layout.
fn read_cmap(data: &[u8]) -> HashMap<u32, String> {
    const MAX_ENTRIES: usize = 100_000;
    let code = |o: &Object| match o {
        Object::String(b, _) if b.len() <= 4 => {
            Some(b.iter().fold(0u32, |c, b| c << 8 | u32::from(*b)))
        }
        _ => None,
    };
    let units = |o: &Object| match o {
        Object::String(b, _) if b.len() == 1 => vec![u16::from(b[0])],
        Object::String(b, _) => b
            .as_chunks::<2>()
            .0
            .iter()
            .take(16)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect(),
        _ => Vec::new(),
    };
    let mut map = HashMap::new();
    let mut lexer = Lexer::new(data);
    while let Some(op) = lexer.next_op() {
        let Op::Named(name, operands) = op else {
            continue;
        };
        if map.len() > MAX_ENTRIES {
            break;
        }
        if name == b"endbfchar" {
            for pair in operands.as_chunks::<2>().0 {
                if let Some(c) = code(&pair[0]) {
                    map.insert(c, String::from_utf16_lossy(&units(&pair[1])));
                }
            }
        } else if name == b"endbfrange" {
            for range in operands.as_chunks::<3>().0 {
                let (Some(low), Some(high)) = (code(&range[0]), code(&range[1])) else {
                    continue;
                };
                for (i, c) in (low..=high).take(65536).enumerate() {
                    if map.len() > MAX_ENTRIES {
                        break;
                    }
                    let text = match &range[2] {
                        Object::Array(items) => match items.get(i) {
                            Some(item) => units(item),
                            None => break,
                        },
                        first => {
                            let mut text = units(first);
                            if let Some(last) = text.last_mut() {
                                *last = last.wrapping_add(i as u16);
                            }
                            text
                        }
                    };
                    map.insert(c, String::from_utf16_lossy(&text));
                }
            }
        }
    }
    map
}
