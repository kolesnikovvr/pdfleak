//! Writes the invented letter that the web page shows first:
//! `cargo run --example gen_example -- docs/example.pdf`.
#[path = "../tests/corpus/mod.rs"]
mod corpus;

/// Width of a Courier character at 10 points.
const STEP: f64 = 6.0;
const LEFT: f64 = 36.0;

fn line(y: u32, text: &str) -> String {
    format!("BT /F1 10 Tf {LEFT} {y} Td ({text}) Tj ET\n")
}

/// A bar over `count` characters, `from` characters into the line at `y`.
fn bar(y: u32, from: usize, count: usize) -> String {
    let x = LEFT + from as f64 * STEP - 2.0;
    let y = f64::from(y) - 3.5;
    let width = count as f64 * STEP + 4.0;
    format!("{x} {y} {width} 12.5 re f\n")
}

fn main() -> std::io::Result<()> {
    let path = std::env::args().nth(1).expect("path of the new file");
    let mut page = String::from(
        "0 g BT /F2 14 Tf 36 411 Td (Tern Lane Housing Office) Tj ET\n\
         BT /F1 10 Tf 36 392 Td (Decision on complaint 24-118, public copy) Tj ET\n\
         0.7 w 36 378 m 384 378 l S\n",
    );
    for (y, text) in [
        (352, "Complaint made by Orla Venn"),
        (334, "Address           9 Tern Lane, flat 6"),
        (316, "Refund paid to    0042 7731 5580"),
        // This one was redacted properly: there is only a bar.
        (298, "Case officer"),
        (266, "The tenant reported damp in both bedrooms on 3 March."),
        (
            250,
            "Our surveyor found that this office had known about the",
        ),
        (
            234,
            "leak since the previous winter and had not repaired it.",
        ),
        (202, "We will mend the roof and refund two months of rent."),
        (
            186,
            "The settlement agreed with the tenant is 1,940 in total.",
        ),
        (108, "Personal details have been removed from this copy."),
    ] {
        page.push_str(&line(y, text));
    }
    for (y, from, count) in [
        (352, 18, 9),
        (334, 18, 19),
        (316, 18, 14),
        (298, 18, 11),
        (250, 40, 15),
        (234, 0, 55),
    ] {
        page.push_str(&bar(y, from, count));
    }
    page.push_str("1 g ");
    page.push_str(&line(48, "DRAFT: legal has not approved this yet"));

    let mut p = corpus::Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
    p.obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    p.obj(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 420 455] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> /Annots [7 0 R] >>",
    );
    p.stream(4, "", page.as_bytes());
    for (id, font) in [(5, "Courier"), (6, "Courier-Bold")] {
        p.obj(
            id,
            &format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /{font} /Encoding /WinAnsiEncoding >>"
            ),
        );
    }
    // The settlement sum, marked for redaction, but the marks were never applied.
    p.obj(
        7,
        "<< /Type /Annot /Subtype /Redact /Rect [280 182.5 318 195] \
         /QuadPoints [280 195 318 195 280 182.5 318 182.5] /IC [0 0 0] /OC [0.7 0 0] /F 4 >>",
    );
    p.obj(
        8,
        "<< /Title (Decision 24-118, public copy) /Author (Maro Quill) >>",
    );
    p.finish(9, "/Info 8 0 R");
    std::fs::write(path, p.out)
}
