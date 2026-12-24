//! Turns a level and the player's choices into a real PDF.
use crate::levels::{Level, Part, Style};
use crate::{CUT, Desk, LABEL, OPEN};

const STEP: f64 = 6.0;
const LEFT: f64 = 36.0;
const LEAD: f64 = 20.0;
const WIDTH: f64 = 420.0;
/// Height of the strip that a crop hides.
const STRIP: f64 = 70.0;
pub const WITHHELD: &str = "[withheld]";

struct Pdf {
    out: Vec<u8>,
    offsets: Vec<(u32, usize)>,
}

impl Pdf {
    fn obj(&mut self, id: u32, body: &str) {
        self.offsets.push((id, self.out.len()));
        self.out
            .extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
    }

    fn stream(&mut self, id: u32, dict: &str, data: &str) {
        let body = format!(
            "<< {dict} /Length {} >>\nstream\n{data}\nendstream",
            data.len()
        );
        self.obj(id, &body);
    }

    /// Writes the cross-reference table; returns its offset for a later update.
    fn finish(&mut self, extra: &str, first: bool) -> usize {
        let start = self.out.len();
        let mut table = String::from("xref\n");
        if first {
            table.push_str("0 1\n0000000000 65535 f \n");
        }
        self.offsets.sort_unstable();
        for (id, offset) in self.offsets.drain(..) {
            table.push_str(&format!("{id} 1\n{offset:010} 00000 n \n"));
        }
        table.push_str(&format!(
            "trailer\n<< /Size 60 /Root 1 0 R /Info 7 0 R {extra} >>\nstartxref\n{start}\n%%EOF\n"
        ));
        self.out.extend_from_slice(table.as_bytes());
        start
    }
}

fn quote(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)");
    format!("({escaped})")
}

pub fn build(level: &Level, desk: &Desk) -> Vec<u8> {
    let mut pdf = Pdf {
        out: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(),
        offsets: Vec::new(),
    };
    if desk.saved_as_update(level) {
        write(&mut pdf, level, &desk.as_received(level));
        let previous = pdf.finish("", true);
        write(&mut pdf, level, desk);
        pdf.finish(&format!("/Prev {previous}"), false);
    } else {
        write(&mut pdf, level, desk);
        pdf.finish("", true);
    }
    pdf.out
}

/// All objects of one version of the document.
fn write(pdf: &mut Pdf, level: &Level, desk: &Desk) {
    let inside = level.lines.iter().filter(|l| !l.outside).count();
    let printed = desk.printed(level);
    let height = 80.0 + (inside + printed.len()) as f64 * LEAD + STRIP;
    let mut page = String::from("0 g\n");
    let mut annots: Vec<String> = Vec::new();
    let mut y = height - 44.0;
    let mut low = STRIP - 24.0;
    let text = |x: f64, y: f64, font: &str, words: &str| {
        format!("BT /{font} 10 Tf {x} {y} Td {} Tj ET\n", quote(words))
    };
    for (line, start) in level.lines.iter().zip(level.starts()) {
        let at = if line.outside { &mut low } else { &mut y };
        let row = *at;
        *at -= LEAD;
        if !desk.present(line) {
            continue;
        }
        let font = if line.style == Style::Head {
            "F2"
        } else {
            "F1"
        };
        let mut x = LEFT;
        for (i, chunk) in line.chunks.iter().enumerate() {
            let how = desk.treatment(level, start + i);
            let wide = chunk.text.len() as f64 * STEP;
            let bar = format!("{} {} {} 13 re f\n", x - 1.0, row - 3.5, wide + 2.0);
            match how {
                OPEN => page.push_str(&text(x, row, font, chunk.text)),
                CUT => page.push_str(&bar),
                LABEL => {
                    page.push_str(&text(x, row, font, WITHHELD));
                    x += WITHHELD.len() as f64 * STEP - wide;
                }
                _ => {
                    page.push_str(&text(x, row, font, chunk.text));
                    page.push_str(&bar);
                }
            }
            for (part, option) in level.parts.iter().zip(&desk.parts) {
                if matches!(part, Part::Mark { chunk, .. } if *chunk == start + i) && *option == 0 {
                    let (a, b, c, d) = (x - 1.0, row - 3.5, x + wide + 1.0, row + 9.5);
                    annots.push(format!(
                        "<< /Type /Annot /Subtype /Redact /Rect [{a} {b} {c} {d}] /QuadPoints \
                         [{a} {d} {c} {d} {a} {b} {c} {b}] /IC [0 0 0] /OC [0.7 0 0] /F 4 >>"
                    ));
                }
            }
            x += wide + STEP;
        }
    }
    for note in &printed {
        page.push_str(&text(LEFT, y, "F1", note));
        y -= LEAD;
    }

    let mut names = String::new();
    let mut info = String::new();
    let mut next = 20;
    for (part, option) in level.parts.iter().zip(&desk.parts) {
        match part {
            Part::Property { key, value, .. } if *option == 0 => {
                info.push_str(&format!("/{key} {} ", quote(value)));
            }
            Part::Comment { by, text, .. } if *option == 0 => annots.push(format!(
                "<< /Type /Annot /Subtype /Text /Rect [390 {y} 408 {}] /T {} /Contents {} /F 2 >>",
                y + 18.0,
                quote(by),
                quote(text)
            )),
            Part::Attachment { body, .. } => {
                if let Some(name) = part.kept_name(*option) {
                    pdf.stream(next, "/Type /EmbeddedFile", body);
                    let name = quote(name);
                    pdf.obj(
                        next + 1,
                        &format!(
                            "<< /Type /Filespec /F {name} /UF {name} /EF << /F {next} 0 R >> >>"
                        ),
                    );
                    names.push_str(&format!("{name} {} 0 R ", next + 1));
                    next += 2;
                }
            }
            _ => {}
        }
    }
    let files = if names.is_empty() {
        String::new()
    } else {
        format!("/Names << /EmbeddedFiles << /Names [{names}] >> >>")
    };
    let crop = if desk.cropped(level) {
        format!("/CropBox [0 {STRIP} {WIDTH} {height}]")
    } else {
        String::new()
    };
    pdf.obj(1, &format!("<< /Type /Catalog /Pages 2 0 R {files} >>"));
    pdf.obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    pdf.obj(
        3,
        &format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {WIDTH} {height}] {crop} /Contents 4 0 R \
             /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> /Annots [{}] >>",
            annots.join(" ")
        ),
    );
    pdf.stream(4, "", &page);
    for (id, font) in [(5, "Courier"), (6, "Courier-Bold")] {
        pdf.obj(
            id,
            &format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /{font} /Encoding /WinAnsiEncoding >>"
            ),
        );
    }
    pdf.obj(7, &format!("<< {info} >>"));
}
