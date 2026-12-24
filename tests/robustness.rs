//! Damaged, hostile and unsupported input must never look clean, crash or hang.
mod corpus;
mod encrypted;

use corpus::Pdf;
use pdfleak::{Limits, Report, check};
use std::process::Command;
use std::time::Duration;

fn limits() -> Limits {
    Limits {
        time: Duration::from_secs(5),
        operations: 300_000,
        stream_bytes: 4 << 20,
        total_bytes: 32 << 20,
    }
}

/// Like the program itself, with a large stack.
fn run(bytes: Vec<u8>) -> Report {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || check(&bytes, &limits()))
        .unwrap()
        .join()
        .expect("the checker panicked")
}

/// A one-page file with extra objects from number 5 on.
fn page(content: &str, page_extra: &str, trailer: &str, add: impl Fn(&mut Pdf)) -> Vec<u8> {
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
    p.obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    p.obj(
        3,
        &format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R {page_extra} >>"
        ),
    );
    p.stream(4, "", content.as_bytes());
    add(&mut p);
    p.finish(20, trailer);
    p.out
}

fn kinds(r: &Report) -> Vec<&str> {
    r.findings().map(|f| f.kind.name()).collect()
}

#[test]
fn mutated_files_do_not_crash() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    for case in corpus::all() {
        for round in 0..40 {
            let mut bytes = case.bytes.clone();
            for _ in 0..1 + round % 8 {
                let at = next() % bytes.len();
                bytes[at] = next() as u8;
            }
            if round % 5 == 0 {
                bytes.truncate(next() % bytes.len());
            }
            run(bytes);
        }
    }
}

#[test]
fn unreadable_input_is_not_clean() {
    let whole = corpus::controls().remove(0).bytes;
    assert_eq!(run(whole.clone()).exit_code(), 0);
    assert_eq!(run(Vec::new()).exit_code(), 2);
    assert_eq!(run(b"hello".to_vec()).exit_code(), 2);
    assert_eq!(run(whole[..whole.len() - 60].to_vec()).exit_code(), 2);
    assert_eq!(run(whole[..500].to_vec()).exit_code(), 2);
    // Encrypted, with a handler nobody knows.
    let locked = page(
        "",
        "",
        "/Encrypt << /Filter /Standard /V 4 /R 4 /O (x) /U (y) /P -4 >>",
        |_| {},
    );
    assert_eq!(run(locked).exit_code(), 2);
}

#[test]
fn partly_supported_pages_are_not_clean() {
    let cases = [
        (
            "damaged operator",
            page("0 g )) @@ 1 1 re f", "", "", |_| {}),
        ),
        (
            "missing font",
            page("BT /F9 10 Tf (x) Tj ET", "", "", |_| {}),
        ),
        ("missing image", page("/Im1 Do", "", "", |_| {})),
        ("unknown filter", {
            page(
                "/X Do",
                "/Resources << /XObject << /X 5 0 R >> >>",
                "",
                |p| {
                    p.stream(5, "/Subtype /Form /BBox [0 0 9 9] /Filter /NoSuch", b"abc");
                },
            )
        }),
        ("cut deflate data", {
            page(
                "/X Do",
                "/Resources << /XObject << /X 5 0 R >> >>",
                "",
                |p| {
                    p.stream(
                        5,
                        "/Subtype /Form /BBox [0 0 9 9] /Filter /FlateDecode",
                        b"\x78\x9c\x4b",
                    );
                },
            )
        }),
    ];
    for (name, bytes) in cases {
        let report = run(bytes);
        assert_eq!(report.exit_code(), 2, "{name}: {report:?}");
    }
}

#[test]
fn hostile_files_stop() {
    // A drawing that draws itself twice.
    let own = page(
        "/X Do",
        "/Resources << /XObject << /X 5 0 R >> >>",
        "",
        |p| {
            p.stream(
                5,
                "/Subtype /Form /BBox [0 0 9 9] /Resources << /XObject << /X 5 0 R >> >>",
                b"/X Do /X Do",
            );
        },
    );
    // Eight levels that each repeat the next level twenty times.
    let wide = page(
        "/X Do",
        "/Resources << /XObject << /X 5 0 R >> >>",
        "",
        |p| {
            for i in 5..13 {
                let dict = format!(
                    "/Subtype /Form /BBox [0 0 9 9] /Resources << /XObject << /X {} 0 R >> >>",
                    i + 1
                );
                p.stream(i, &dict, "/X Do ".repeat(20).as_bytes());
            }
            p.stream(13, "/Subtype /Form /BBox [0 0 9 9]", b"0 g");
        },
    );
    let deep = page(&"[".repeat(100_000), "", "", |_| {});
    let saves = page(&"q ".repeat(100_000), "", "", |_| {});
    for bytes in [own, wide, deep, saves] {
        let report = run(bytes);
        assert_eq!(report.exit_code(), 2, "{report:?}");
    }
}

#[test]
fn metadata_and_attachments() {
    let bytes = page("", "", "/Info 5 0 R", |p| {
        p.obj(
            5,
            "<< /Author (Maro Quill) /Producer (Invented 1) /Title () >>",
        );
        p.stream(
            6,
            "/Type /Metadata /Subtype /XML",
            b"<rdf:Description pdf:Keywords=\"budget &amp; plan\"><dc:creator><rdf:Seq><rdf:li>Orla Venn</rdf:li></rdf:Seq></dc:creator></rdf:Description>",
        );
        p.obj(
            7,
            "<< /Type /Filespec /F (prices.xlsx) /EF << /F 8 0 R >> >>",
        );
        p.stream(8, "/Type /EmbeddedFile", b"1;2;3");
    });
    let report = run(bytes);
    let texts = |items: Vec<&pdfleak::Finding>| -> Vec<String> {
        items.iter().map(|f| f.text.clone()).collect()
    };
    let found = texts(report.findings().collect());
    assert_eq!(
        found,
        ["prices.xlsx", "Author: Maro Quill", "Author: Orla Venn"]
    );
    let notes = texts(report.notes().collect());
    assert_eq!(notes, ["Producer: Invented 1", "Keywords: budget & plan"]);
}

/// A title alone is no reason for exit code 1.
#[test]
fn ordinary_properties_are_notes() {
    let bytes = page(
        "",
        "",
        "/Info << /Title (Plan) /Subject (x) /PTEX.Fullbanner (y) >>",
        |_| {},
    );
    let report = run(bytes);
    assert_eq!((report.exit_code(), report.notes().count()), (0, 3));
    let bytes = page(
        "",
        "",
        "/Info << /Title (C:\\\\Users\\\\orla\\\\plan.docx) >>",
        |_| {},
    );
    assert_eq!(run(bytes).exit_code(), 1);
}

/// Word ends every file with a second table that changes nothing.
#[test]
fn empty_update_is_no_revision() {
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
    p.obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    p.obj(3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>");
    let prev = p.finish(20, "");
    let table = p.out.len();
    p.out.extend_from_slice(
        format!("xref\n0 0\ntrailer\n<< /Size 20 /Root 1 0 R /Prev {prev} >>\nstartxref\n{table}\n%%EOF\n")
            .as_bytes(),
    );
    let report = run(p.out);
    assert_eq!(report.exit_code(), 0, "{report:?}");
}

#[test]
fn black_annotations_cover_text() {
    let font = "/Resources << /Font << /F 5 0 R >> >>";
    for annot in [
        "/Subtype /Square /Rect [70 690 200 715] /IC [0 0 0]",
        "/Subtype /Highlight /Rect [70 690 200 715] /C [0 0 0] /QuadPoints [70 715 200 715 70 690 200 690]",
    ] {
        let extra = format!("{font} /Annots [<< /Type /Annot {annot} >>]");
        let bytes = page("BT /F 10 Tf 72 700 Td (Orla Venn) Tj ET", &extra, "", |p| {
            p.obj(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>");
        });
        let report = run(bytes);
        assert_eq!(kinds(&report), ["covered_text"], "{annot}: {report:?}");
    }
}

#[test]
fn program_exit_codes_and_escaping() {
    let folder = std::env::temp_dir().join(format!("pdfleak-test-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let leaky = page("", "", "/Info << /Author (\\033[2Jevil\\n) >>", |_| {});
    let clean = corpus::controls().remove(0).bytes;
    for (name, bytes, code) in [("a", leaky, 1), ("b", clean, 0), ("c", b"junk".to_vec(), 2)] {
        let file = folder.join(name);
        std::fs::write(&file, bytes).unwrap();
        for json in [false, true] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_pdfleak"));
            if json {
                command.arg("--json");
            }
            let out = command.arg(&file).output().unwrap();
            assert_eq!(out.status.code(), Some(code), "{name}");
            assert!(!out.stdout.contains(&0x1B));
            if json {
                serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap();
            }
        }
    }
    let missing = Command::new(env!("CARGO_BIN_EXE_pdfleak"))
        .arg(folder.join("none"))
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    std::fs::remove_dir_all(&folder).unwrap();
}

const FONT: &str = "/Font << /F 5 0 R >>";
const VISIBLE: &str = "BT /F 10 Tf 72 500 Td (Public) Tj ET\n";
const SECRET: &str = "BT /F 10 Tf 72 700 Td (Orla Venn) Tj ET\n";

/// Like `page`, with Courier as `/F` and more resources.
fn text_page(content: &str, resources: &str, extra: &str, add: impl Fn(&mut Pdf)) -> Report {
    let extra = format!("/Resources << {FONT} {resources} >> {extra}");
    run(page(content, &extra, "", |p| {
        p.obj(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>");
        add(p);
    }))
}

/// 1: form data in XML is no forgotten attachment, but loose file data is.
#[test]
fn xfa_parts_are_no_attachments() {
    let file = |trailer: &str, xfa: &str| {
        let mut p = Pdf::new();
        p.obj(1, &format!("<< /Type /Catalog /Pages 2 0 R {xfa} >>"));
        p.obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        p.obj(3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>");
        p.stream(4, "/Type /EmbeddedFile", b"<x/>");
        p.finish(20, trailer);
        run(p.out)
    };
    let form = file("", "/AcroForm << /Fields [] /XFA [(template) 4 0 R] >>");
    assert!(kinds(&form).is_empty(), "{form:?}");
    assert_eq!(form.exit_code(), 2);
    let used = file("", "/Extra 4 0 R");
    assert!(!used.items[0].detail.contains("nothing refers"));
    let loose = file("", "");
    assert!(loose.items[0].detail.contains("nothing refers"));
}

/// 2: bar, label, identical bar. Text that was there before the first bar still counts.
#[test]
fn repeated_label_is_a_note() {
    let bar = "0 g 70 695 90 14 re f\n";
    let label = "1 g BT /F 8 Tf 72 700 Td (Exempt 7) Tj ET\n";
    let report = text_page(&format!("{VISIBLE}{bar}{label}{bar}"), "", "", |_| {});
    assert_eq!(report.exit_code(), 0, "{report:?}");
    assert_eq!(report.items[0].kind.name(), "repeated_label");
    let report = text_page(
        &format!("{VISIBLE}{SECRET}{bar}{label}{bar}"),
        "",
        "",
        |_| {},
    );
    assert_eq!(kinds(&report), ["covered_text"]);
    // A different bar on top is no repetition.
    let other = "0 g 60 690 120 30 re f\n";
    let report = text_page(&format!("{VISIBLE}{bar}{label}{other}"), "", "", |_| {});
    assert_eq!(kinds(&report), ["covered_text"]);
}

/// 3: viewers draw these although the file stores no picture of them.
#[test]
fn drawn_annotations_without_picture_are_gaps() {
    let check = |annot: &str| {
        let extra = format!("/Annots [<< /Type /Annot /Rect [70 690 200 715] {annot} >>]");
        text_page(&format!("{VISIBLE}{SECRET}"), "", &extra, |_| {}).exit_code()
    };
    assert_eq!(
        check("/Subtype /Ink /InkList [[70 700 200 700]] /BS << /W 18 >>"),
        2
    );
    assert_eq!(
        check("/Subtype /Polygon /Vertices [70 690 200 690 200 715] /IC [0 0 0]"),
        2
    );
    assert_eq!(check("/Subtype /Square /C [0 0 0] /BS << /W 20 >>"), 2);
    assert_eq!(check("/Subtype /Square /C [0 0 0] /BS << /W 1 >>"), 0);
    assert_eq!(check("/Subtype /Widget /FT /Tx"), 0);
}

/// 4: text that only software sees.
#[test]
fn text_that_is_never_shown() {
    let hidden = "/Span << /ActualText (Orla Venn) >> BDC 0 g 72 695 90 14 re f EMC\n";
    let report = text_page(&format!("{VISIBLE}{hidden}"), "", "", |_| {});
    assert_eq!(kinds(&report), ["hidden_description"]);
    let same = "/Span << /ActualText (Public) >> BDC\n";
    let report = text_page(&format!("{same}{VISIBLE}EMC\n"), "", "", |_| {});
    assert_eq!(report.exit_code(), 0, "{report:?}");

    let element = |role: &str| {
        text_page(VISIBLE, "", "", |p| {
            p.obj(
                6,
                &format!("<< /S /{role} /Pg 3 0 R /Alt (Portrait of Orla Venn) /K 0 >>"),
            );
        })
    };
    assert_eq!(kinds(&element("Span")), ["hidden_description"]);
    let figure = element("Figure");
    assert_eq!((figure.exit_code(), figure.notes().count()), (0, 1));

    let clip_only = "q BT 7 Tr /F 10 Tf 72 700 Td (Orla Venn) Tj ET Q\n";
    let report = text_page(&format!("{VISIBLE}{clip_only}"), "", "", |_| {});
    assert_eq!(kinds(&report), ["invisible_text"]);
    let painted = "q BT 7 Tr /F 10 Tf 72 700 Td (Orla Venn) Tj ET 0 0 612 792 re f Q\n";
    let report = text_page(&format!("{VISIBLE}{painted}"), "", "", |_| {});
    assert_eq!(report.exit_code(), 0, "{report:?}");

    let note =
        "/Annots [<< /Type /Annot /Subtype /Text /F 2 /Rect [0 0 9 9] /Contents (Ask Orla) >>]";
    assert_eq!(
        kinds(&text_page(VISIBLE, "", note, |_| {})),
        ["hidden_annotation"]
    );
}

/// 4: a spot colour and a plain image as background.
#[test]
fn background_colours() {
    let spot = "/ColorSpace << /S [/Separation /Black /DeviceGray << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [0] /N 1 >>] >>";
    let content = format!("{VISIBLE}/S cs 1 scn 70 695 90 14 re f 0 g\n{SECRET}");
    let report = text_page(&content, spot, "", |_| {});
    assert_eq!(kinds(&report), ["invisible_text"]);
    let content = format!("{VISIBLE}q 612 0 0 99 0 650 cm /I Do Q 1 g\n{SECRET}");
    let report = text_page(&content, "/XObject << /I 6 0 R >>", "", |p| {
        let dict = "/Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8";
        p.stream(6, dict, &[255]);
    });
    assert_eq!(kinds(&report), ["invisible_text"]);
}

/// 4: a photo may or may not have the colour of the text on it.
#[test]
fn unknown_background_is_a_gap() {
    let content = format!("{VISIBLE}q 612 0 0 99 0 650 cm /I Do Q 1 g\n{SECRET}");
    let on = |dict: &str, data: &[u8]| {
        text_page(&content, "/XObject << /I 6 0 R >>", "", |p| {
            let size =
                "/Subtype /Image /Width 2 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray";
            p.stream(6, &format!("{size} {dict}"), data);
        })
        .exit_code()
    };
    assert_eq!(on("/Filter /DCTDecode", b"no real photo"), 2);
    assert_eq!(on("", &[0, 255]), 2);
    assert_eq!(on("", &[0, 99]), 0);
}

/// 5: scans, and text beyond the visible part of the page.
#[test]
fn pictures_and_cropped_pages() {
    let scan = |content: &str| {
        text_page(content, "/XObject << /I 6 0 R >>", "", |p| {
            let dict =
                "/Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8";
            p.stream(6, dict, &[255, 0]);
        })
    };
    assert_eq!(scan("q 612 0 0 792 0 0 cm /I Do Q").exit_code(), 2);
    assert_eq!(
        scan(&format!("{VISIBLE}q 99 0 0 99 0 0 cm /I Do Q")).exit_code(),
        0
    );
    let content = format!("{VISIBLE}{SECRET}");
    let report = text_page(&content, "", "/CropBox [0 0 612 600]", |_| {});
    assert_eq!(kinds(&report), ["text_outside_page"]);
}

/// 8: a small file must not expand into gigabytes, whether in objects or in page content.
#[test]
fn expansion_is_bounded() {
    use std::io::Write;
    let body = [b"500 0 [".as_slice(), &b"0 ".repeat(15 << 20), b"]"].concat();
    let mut zip = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zip.write_all(&body).unwrap();
    let packed = zip.finish().unwrap();
    let bytes = page("", "", "", |p| {
        p.stream(
            5,
            "/Type /ObjStm /N 1 /First 6 /Filter /FlateDecode",
            &packed,
        );
    });
    let report = std::thread::spawn(move || check(&bytes, &Limits::default()))
        .join()
        .unwrap();
    assert!(
        report.gaps.iter().any(|g| g.contains("expand")),
        "{report:?}"
    );
    assert_eq!(
        run(page(&"[0 0 0] ".repeat(100_000), "", "", |_| {})).exit_code(),
        2
    );
}

/// An update that was cut off before its end marker is not read, so the file is not fully checked.
#[test]
fn unfinished_update_is_not_clean() {
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
    p.obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    p.obj(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>",
    );
    p.stream(4, "", b"BT /F1 10 Tf 72 700 Td (Public) Tj ET");
    p.obj(
        5,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>",
    );
    let prev = p.finish(6, "");
    let first = p.out.clone();
    p.stream(
        4,
        "",
        b"BT /F1 10 Tf 72 700 Td (Orla Venn) Tj ET 0 g 70 690 90 30 re f",
    );
    p.finish(6, &format!("/Prev {prev}"));
    let whole = p.out;
    assert_eq!(run(whole.clone()).exit_code(), 1);

    let end = whole.len();
    for cut in [2, 7, 8, 20, 60, 200, end - first.len() - 1] {
        let report = run(whole[..end - cut].to_vec());
        assert_ne!(report.exit_code(), 0, "{cut} bytes missing");
    }
    let report = run(whole[..end - 7].to_vec());
    assert_eq!(report.exit_code(), 2);
    assert!(report.gaps[0].contains("unread data"), "{report:?}");

    for padding in [&b""[..], b"\r\n", b" \t\x0C\n", &[0; 5000]] {
        let report = run([&first, padding].concat());
        assert_eq!(report.exit_code(), 0, "{report:?}");
    }
    assert_eq!(run([&first[..], b"x"].concat()).exit_code(), 2);
}

#[test]
fn encrypted_files_are_not_clean() {
    for (name, bytes) in encrypted::all(&corpus::defects()[0].bytes) {
        let report = run(bytes);
        assert_eq!(report.exit_code(), 2, "{name}");
        assert!(report.gaps[0].contains("encrypted"), "{name}: {report:?}");
    }
}
