//! Synthetic PDFs with known defects, written byte by byte without a PDF library so that the
//! generator shares no code with the detector. All names and numbers are invented.
//!
//! The expectations were fixed before the detector was written.
#![allow(dead_code)]

/// One expected finding: the kind, text that must be in a snippet, text that must not be.
pub struct Expect {
    pub kind: &'static str,
    pub contains: &'static str,
    pub excludes: &'static str,
}

pub struct Case {
    pub name: &'static str,
    /// Empty for a clean control.
    pub expect: Vec<Expect>,
    pub bytes: Vec<u8>,
}

fn exp(kind: &'static str, contains: &'static str, excludes: &'static str) -> Expect {
    Expect {
        kind,
        contains,
        excludes,
    }
}

/// Collects numbered objects and writes a classic cross-reference table.
pub struct Pdf {
    pub out: Vec<u8>,
    offsets: Vec<(u32, usize)>,
}

impl Pdf {
    pub fn new() -> Self {
        Pdf {
            out: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(),
            offsets: Vec::new(),
        }
    }

    pub fn obj(&mut self, id: u32, body: &str) {
        self.offsets.push((id, self.out.len()));
        self.out
            .extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
    }

    pub fn stream(&mut self, id: u32, dict: &str, data: &[u8]) {
        self.offsets.push((id, self.out.len()));
        self.out.extend_from_slice(
            format!("{id} 0 obj\n<< {dict} /Length {} >>\nstream\n", data.len()).as_bytes(),
        );
        self.out.extend_from_slice(data);
        self.out.extend_from_slice(b"\nendstream\nendobj\n");
    }

    /// Write the table and trailer. Returns the offset of the table for a later `/Prev`.
    pub fn finish(&mut self, size: u32, extra: &str) -> usize {
        let start = self.out.len();
        let mut table = String::from("xref\n");
        if !extra.contains("/Prev") {
            table.push_str("0 1\n0000000000 65535 f \n");
        }
        self.offsets.sort_unstable();
        for (id, offset) in self.offsets.drain(..) {
            table.push_str(&format!("{id} 1\n{offset:010} 00000 n \n"));
        }
        table.push_str(&format!(
            "trailer\n<< /Size {size} /Root 1 0 R {extra} >>\nstartxref\n{start}\n%%EOF\n"
        ));
        self.out.extend_from_slice(table.as_bytes());
        start
    }
}

/// `F1` is Courier (0.6 em per character), so expected positions are easy to compute by hand.
const RESOURCES: &str = "/Font << /F1 5 0 R /F2 6 0 R >> /ExtGState << /Half << /ca 0.4 >> /Mul << /BM /Multiply >> >> \
     /XObject << /X1 7 0 R >>";

fn base(content: &str, page_extra: &str) -> Pdf {
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
    p.obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    p.obj(
        3,
        &format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << {RESOURCES} >> {page_extra} >>"
        ),
    );
    p.stream(4, "", content.as_bytes());
    p.obj(
        5,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>",
    );
    // Deliberately odd explicit widths: every character is 1 em wide.
    let widths = vec!["1000"; 95].join(" ");
    p.obj(
        6,
        &format!(
            "<< /Type /Font /Subtype /TrueType /BaseFont /Invented /FirstChar 32 /LastChar 126 /Widths [{widths}] /Encoding /WinAnsiEncoding >>"
        ),
    );
    p
}

const FORM_EMPTY: &str = "/Type /XObject /Subtype /Form /BBox [0 0 1 1]";

fn simple(content: &str) -> Vec<u8> {
    simple_with(content, "", FORM_EMPTY, b"")
}

fn simple_with(content: &str, page_extra: &str, xobject: &str, data: &[u8]) -> Vec<u8> {
    let mut p = base(content, page_extra);
    p.stream(7, xobject, data);
    p.finish(20, "");
    p.out
}

/// 10 pt Courier: "Payee: " is 7 characters, so what follows starts at 72 + 42 = 114.
/// "Orla Venn" is 9 characters, ending at 168.
const PAYEE: &str = "BT /F1 10 Tf 72 700 Td (Payee: Orla Venn approved) Tj ET\n";

pub fn defects() -> Vec<Case> {
    let mut cases = Vec::new();
    let mut add = |name, expect, bytes| {
        cases.push(Case {
            name,
            expect,
            bytes,
        })
    };

    add(
        "d01_black_rect",
        vec![exp("covered_text", "Orla Venn", "approved")],
        simple(&format!("{PAYEE}0 g 113 697 56 12 re f\n")),
    );

    // Page turned by 30 degrees and scaled by 2; the text has its own scaling matrix.
    // In the turned system the text starts at (100, 0), 6 units per character.
    add(
        "d02_rotated_scaled",
        vec![exp("covered_text", "code 7731", "Door")],
        simple(
            "q 1.7320508 1 -1 1.7320508 150 300 cm\n\
             BT /F1 1 Tf 10 0 0 10 0 0 Tm (Door code 7731 today) Tj ET\n\
             0 0 0 rg 29 -3 56 12 re f\nQ\n",
        ),
    );

    add(
        "d03_path_rectangle",
        vec![exp("covered_text", "Orla Venn", "Payee")],
        simple(&format!(
            "{PAYEE}q 0 0 0 1 k 113 697 m 169 697 l 169 709 l 113 709 l h f* Q\n"
        )),
    );

    // F2 has 1 em widths: "Rate " is 5 characters of 10 pt, "88 percent" covers 122..222.
    add(
        "d04_non_black_fill",
        vec![exp("covered_text", "88 percent", "Rate")],
        simple(
            "BT /F2 10 Tf 72 700 Td (Rate 88 percent net) Tj ET\n0.2 0.35 0.6 rg 121 697 102 12 re f\n",
        ),
    );

    add(
        "d05_covering_image",
        vec![exp("covered_text", "Orla Venn", "approved")],
        simple_with(
            &format!("{PAYEE}q 56 0 0 12 113 697 cm /X1 Do Q\n"),
            "",
            "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
            &[0x10, 0x20, 0x20, 0x10],
        ),
    );

    // The bar lives in a form whose matrix moves and stretches it onto the text.
    add(
        "d06_form_xobject",
        vec![exp("covered_text", "Orla Venn", "Payee")],
        simple_with(
            &format!("{PAYEE}q 1 0 0 1 100 690 cm /X1 Do Q\n"),
            "",
            "/Type /XObject /Subtype /Form /BBox [0 0 28 6] /Matrix [2 0 0 2 13 7] /Resources << >>",
            b"0 g 0 0 28 6 re f",
        ),
    );

    add(
        "d07_type0_cid",
        vec![exp("covered_text", "\u{0416}\u{0443}\u{043A}", "ok")],
        type0(),
    );

    add(
        "d08_redact_annotation",
        vec![exp("unapplied_redaction", "Orla Venn", "approved")],
        simple_with(
            PAYEE,
            "/Annots [<< /Type /Annot /Subtype /Redact /Rect [113 697 169 709] /QuadPoints [113 709 169 709 113 697 169 697] /IC [0 0 0] >>]",
            FORM_EMPTY,
            b"",
        ),
    );

    add(
        "d09_invisible_text",
        vec![
            exp("invisible_text", "draft for Maro Quill", "Public"),
            exp("invisible_text", "reserve price 640", "Public"),
        ],
        simple(
            "BT /F1 10 Tf 72 700 Td (Public notice) Tj ET\n\
             1 g BT /F1 10 Tf 72 660 Td (draft for Maro Quill) Tj ET\n\
             0 g BT 3 Tr /F1 10 Tf 72 620 Td (reserve price 640) Tj ET\n",
        ),
    );

    add(
        "d10_earlier_revision",
        vec![exp("earlier_revision", "Orla Venn", "approved")],
        revision(),
    );
    cases
}

/// CIDs 1.. are mapped to Cyrillic and Latin letters by ToUnicode; widths come from /W.
fn type0() -> Vec<u8> {
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
    p.obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    p.obj(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    );
    // o k space Zh u k space o k; widths 500 500 250 900 500 400: the word spans 1.25..3.05 em.
    p.stream(
        4,
        "",
        b"BT /F1 20 Tf 100 500 Td <000100020003000400050006000300010002> Tj ET\n0 g 124.5 495 37 22 re f\n",
    );
    p.obj(
        5,
        "<< /Type /Font /Subtype /Type0 /BaseFont /Invented /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>",
    );
    p.obj(
        6,
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Invented /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /DW 1000 /W [1 2 500 3 [250 900 500 400]] >>",
    );
    p.stream(
        7,
        "",
        b"/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CMapName /X def\n/CMapType 2 def\n\
          1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n\
          6 beginbfchar\n<0001> <006F>\n<0002> <006B>\n<0003> <0020>\n<0004> <0416>\n<0005> <0443>\n<0006> <043A>\nendbfchar\n\
          endcmap\nend\nend",
    );
    p.finish(8, "");
    p.out
}

fn revision() -> Vec<u8> {
    let mut p = base(PAYEE, "");
    p.stream(7, FORM_EMPTY, b"");
    let prev = p.finish(20, "");
    // Payee removed properly from the page, but only in an update appended to the file.
    p.stream(
        4,
        "",
        b"BT /F1 10 Tf 72 700 Td (Payee: approved) Tj ET\n0 g 113 717 56 12 re f\n",
    );
    p.finish(20, &format!("/Prev {prev}"));
    p.out
}

pub fn controls() -> Vec<Case> {
    let mut cases = Vec::new();
    let mut add = |name, bytes| {
        cases.push(Case {
            name,
            expect: Vec::new(),
            bytes,
        })
    };
    add(
        "c01_text_after_background",
        simple(
            "0.1 0.1 0.4 rg 72 690 300 20 re f\n1 g BT /F1 10 Tf 80 697 Td (Item     Price) Tj ET\n\
             1 1 0 rg 72 660 100 14 re f\n0 g BT /F1 10 Tf 76 664 Td (Highlighted) Tj ET\n",
        ),
    );
    add(
        "c02_transparent_highlight",
        simple(&format!(
            "{PAYEE}q /Half gs 1 1 0 rg 113 697 56 12 re f Q\nq /Mul gs 1 1 0 rg 72 697 41 12 re f Q\n"
        )),
    );
    add(
        "c03_normal_page",
        simple(
            "BT /F1 12 Tf 14 TL 72 720 Td (Meeting notes) Tj T* [(Agenda) -300 (and) 20 ( items)] TJ\n\
             (Second line) ' ET\n0.5 w 72 680 m 300 680 l S\n72 600 200 50 re S\n",
        ),
    );
    // Bars touch the text line from above, below and the right, and one is an underline.
    add(
        "c04_adjacent_rectangle",
        simple(
            "BT /F1 10 Tf 72 700 Td (Payee: Orla Venn approved) Tj ET\n\
             0 g 72 708.5 200 10 re f 72 686 200 11.5 re f 228.5 697 60 12 re f 72 698 156 0.8 re f\n",
        ),
    );
    add(
        "c05_properly_redacted",
        simple(
            "BT /F1 10 Tf 72 700 Td (Payee: ) Tj 96 0 Td ( approved) Tj ET\n0 g 113 697 56 12 re f\n\
             1 g BT /F1 7 Tf 120 700 Td (REDACTED) Tj ET\n",
        ),
    );
    add(
        "c06_text_over_image",
        simple_with(
            "q 300 0 0 100 72 650 cm /X1 Do Q\n1 g BT /F1 10 Tf 80 700 Td (Caption on a photo) Tj ET\n",
            "",
            "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
            &[0x10, 0x20, 0x20, 0x10],
        ),
    );
    // A large bar limited by a clip path to an empty area, and an even-odd frame around text.
    add(
        "c07_clipped_bar_and_frame",
        simple(&format!(
            "{PAYEE}q 300 100 100 100 re W n 0 g 0 0 612 792 re f Q\n\
             0 g 60 680 300 50 re 68 690 280 30 re f*\n"
        )),
    );
    cases
}

pub fn all() -> Vec<Case> {
    let mut cases = defects();
    cases.extend(controls());
    cases
}
