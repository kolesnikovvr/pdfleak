//! A tolerant reader of content streams. It never stops at a bad token, but remembers that it
//! saw one, so that a damaged page is reported as only partly checked.
use lopdf::{Dictionary, Object, StringFormat};

const MAX_DEPTH: usize = 40;
const MAX_OPERANDS: usize = 4096;
/// Values in one operation, nested ones included; bounds memory.
const MAX_VALUES: usize = 200_000;

pub struct Lexer<'a> {
    data: &'a [u8],
    pos: usize,
    values: usize,
    pub damaged: bool,
}

pub enum Op {
    Named(Vec<u8>, Vec<Object>),
    InlineImage(Dictionary),
}

enum Token {
    Value(Object),
    Word(Vec<u8>),
    Close(u8),
    End,
}

fn is_space(c: u8) -> bool {
    matches!(c, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delimiter(c: u8) -> bool {
    b"()<>[]{}/%".contains(&c)
}

fn hex(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Lexer {
            data,
            pos: 0,
            values: 0,
            damaged: false,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    fn skip_space(&mut self) {
        while let Some(c) = self.peek() {
            if c == b'%' {
                while self.peek().is_some_and(|c| c != 10 && c != 13) {
                    self.pos += 1;
                }
            } else if is_space(c) {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    pub fn next_op(&mut self) -> Option<Op> {
        let mut operands = Vec::new();
        self.values = 0;
        loop {
            match self.token(0) {
                Token::End => {
                    if !operands.is_empty() {
                        self.damaged = true;
                    }
                    return None;
                }
                Token::Value(value) => {
                    if operands.len() < MAX_OPERANDS {
                        operands.push(value);
                    } else {
                        self.damaged = true;
                    }
                }
                Token::Close(_) => self.damaged = true,
                Token::Word(word) if word == b"BI" => {
                    return Some(Op::InlineImage(self.inline_image()));
                }
                Token::Word(word) => return Some(Op::Named(word, operands)),
            }
        }
    }

    fn token(&mut self, depth: usize) -> Token {
        self.skip_space();
        let Some(c) = self.peek() else {
            return Token::End;
        };
        self.values += 1;
        if depth > MAX_DEPTH || self.values > MAX_VALUES {
            self.damaged = true;
            self.pos = self.data.len();
            return Token::End;
        }
        match c {
            b'/' => {
                self.pos += 1;
                Token::Value(Object::Name(self.name()))
            }
            b'(' => Token::Value(self.literal()),
            b'<' if self.data.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                Token::Value(Object::Dictionary(self.dictionary(depth, b'>')))
            }
            b'<' => Token::Value(self.hex_string()),
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    match self.token(depth + 1) {
                        Token::Value(v) => items.push(v),
                        Token::Close(b']') => break,
                        Token::End => {
                            self.damaged = true;
                            break;
                        }
                        _ => self.damaged = true,
                    }
                }
                Token::Value(Object::Array(items))
            }
            b'>' if self.data.get(self.pos + 1) == Some(&b'>') => {
                self.pos += 2;
                Token::Close(b'>')
            }
            b']' => {
                self.pos += 1;
                Token::Close(b']')
            }
            c if is_delimiter(c) => {
                self.pos += 1;
                Token::Close(c)
            }
            _ => self.word(),
        }
    }

    fn word(&mut self) -> Token {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|c| !is_space(c) && !is_delimiter(c))
        {
            self.pos += 1;
        }
        let word = &self.data[start..self.pos];
        match word {
            b"true" => return Token::Value(Object::Boolean(true)),
            b"false" => return Token::Value(Object::Boolean(false)),
            b"null" => return Token::Value(Object::Null),
            _ => {}
        }
        if word[0].is_ascii_digit() || b"+-.".contains(&word[0]) {
            return Token::Value(Object::Real(self.number(word)));
        }
        Token::Word(word.to_vec())
    }

    fn number(&mut self, word: &[u8]) -> f64 {
        let text = std::str::from_utf8(word).unwrap_or("");
        if let Ok(v) = text.parse::<f64>()
            && v.is_finite()
        {
            return v;
        }
        // Seen in real files: "--5", "1.2.3", "12-34". Keep the readable start.
        let negative = text.starts_with('-');
        let digits = text.trim_start_matches(['+', '-']);
        let mut dots = 0;
        let end = digits
            .find(|c: char| {
                dots += usize::from(c == '.');
                !(c.is_ascii_digit() || (c == '.' && dots == 1))
            })
            .unwrap_or(digits.len());
        let value = digits[..end].parse::<f64>().unwrap_or(0.0);
        if end == 0 {
            self.damaged = true;
        }
        if negative { -value } else { value }
    }

    fn name(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(c) = self.peek() {
            if is_space(c) || is_delimiter(c) {
                break;
            }
            self.pos += 1;
            if c == b'#'
                && let (Some(a), Some(b)) = (
                    self.data.get(self.pos).copied().and_then(hex),
                    self.data.get(self.pos + 1).copied().and_then(hex),
                )
            {
                out.push(a * 16 + b);
                self.pos += 2;
            } else {
                out.push(c);
            }
        }
        out
    }

    fn literal(&mut self) -> Object {
        self.pos += 1;
        let mut depth = 1;
        let mut out = Vec::new();
        while let Some(c) = self.peek() {
            self.pos += 1;
            match c {
                b'(' => {
                    depth += 1;
                    out.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Object::String(out, StringFormat::Literal);
                    }
                    out.push(c);
                }
                b'\\' => {
                    let Some(e) = self.peek() else { break };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(10),
                        b'r' => out.push(13),
                        b't' => out.push(9),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut v = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        v = v * 8 + u32::from(d - b'0');
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v as u8);
                        }
                        other => out.push(other),
                    }
                }
                _ => out.push(c),
            }
        }
        self.damaged = true;
        Object::String(out, StringFormat::Literal)
    }

    fn hex_string(&mut self) -> Object {
        self.pos += 1;
        let mut out = Vec::new();
        let mut high = None;
        loop {
            let Some(c) = self.peek() else {
                self.damaged = true;
                break;
            };
            self.pos += 1;
            if c == b'>' {
                break;
            }
            match (hex(c), high) {
                (Some(d), None) => high = Some(d),
                (Some(d), Some(h)) => {
                    out.push(h * 16 + d);
                    high = None;
                }
                (None, _) if is_space(c) => {}
                _ => self.damaged = true,
            }
        }
        if let Some(h) = high {
            out.push(h * 16);
        }
        Object::String(out, StringFormat::Hexadecimal)
    }

    /// Reads key and value pairs until `>>`, or until the word `ID` for an inline image.
    fn dictionary(&mut self, depth: usize, end: u8) -> Dictionary {
        let mut dict = Dictionary::new();
        let mut key: Option<Vec<u8>> = None;
        loop {
            match self.token(depth + 1) {
                Token::Value(value) => match (key.take(), value) {
                    (None, Object::Name(name)) => key = Some(name),
                    (Some(k), v) => dict.set(k, v),
                    _ => self.damaged = true,
                },
                Token::Close(b'>') if end == b'>' => return dict,
                Token::Word(w) if w == b"ID" && end == b'I' => return dict,
                Token::End => {
                    self.damaged = true;
                    return dict;
                }
                _ => self.damaged = true,
            }
        }
    }

    fn inline_image(&mut self) -> Dictionary {
        let dict = self.dictionary(0, b'I');
        self.pos += 1;
        let mut i = self.pos;
        while i + 1 < self.data.len() {
            let starts = i == self.pos || is_space(self.data[i - 1]);
            let ends = self.data.get(i + 2).is_none_or(|c| is_space(*c));
            if starts && ends && &self.data[i..i + 2] == b"EI" {
                // Image data can contain "EI" by chance; page operators after it are ASCII.
                let rest = &self.data[i + 2..self.data.len().min(i + 12)];
                if rest.iter().all(|c| is_space(*c) || (32..127).contains(c)) {
                    self.pos = i + 2;
                    return dict;
                }
            }
            i += 1;
        }
        self.damaged = true;
        self.pos = self.data.len();
        dict
    }
}
