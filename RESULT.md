# Results

The tables below describe the first version. The review at the end led to the current one.

## Feasibility gate: passed

Date: 2026-12-24. The gate asked for at least 8 of 10 planted defects and no false alarm on the
clean controls. The expectations in `tests/corpus/mod.rs` were written before the detector and
were not changed (same SHA-256 before the detector and at the end, `9a2be41f...`).

| Run | Defects found, with the right text | False alarms (7 controls) |
|---|---|---|
| First run | 9 of 10 | 0 |
| After one fix | 10 of 10 | 0 |

The miss in the first run was d07 (Type0 font): the covered characters were located, but shown as
unknown characters because the library's ToUnicode parser rejected the map. The program now reads
these maps itself. So 10 of 10 is a result after seeing the test, 9 of 10 is the blind one.

The same author wrote the corpus and the detector, and the files are tiny. This shows that the
approach works, not how often it fails on real documents.

| Case | Result |
|---|---|
| d01 black rectangle; d02 rotated and scaled; d03 rectangle from a path; d04 non-black fill | found |
| d05 covering image; d06 bar in a Form XObject; d07 Type0 font with ToUnicode | found |
| d08 redaction mark not applied; d09 white and inkless text; d10 earlier revision | found |
| c01 text after its background; c02 transparent highlight; c03 normal page; c04 adjacent bars | silent |
| c05 proper redaction; c06 text over an image; c07 clipped bar and hollow frame | silent |

## PDFs from other programs

| File | Result |
|---|---|
| Chrome 159, bar and white text planted | both found, neighbouring words not included |
| LibreOffice Draw 26.2, bar planted | found |
| Chrome, LibreOffice Draw, LibreOffice Writer, all clean | no covered or invisible text; title reported for two |
| Word 2021 readme already on this machine | author; at first also a false `earlier_revision`, now fixed |
| Two Acrobat Distiller 8 manuals | author and title only |
| One encrypted manual | not checked, exit code 2 |

The false alarm came from the empty second cross-reference table that Word writes. It was not in
the planned controls, so more false alarms on real files should be expected.

**What "no false alarms on 7 controls" does not show:** the controls are one-page files made by the
author of the detector, for situations that author had thought of. They say nothing about how often real
documents cause false alarms. The review below did find some.

## Compared with x-ray

Based on reading its README and `pdf_utils.py`. x-ray was not installed or run, so there is no
side-by-side measurement.

x-ray already handles paint order, any opaque fill colour, and text in the same colour as a
rectangle. It also renders the area and drops it unless it is one solid colour, which pdfleak
does not do. Bars over text are therefore **not** a new capability.

Added in the first version, as far as its source shows: covering images, shapes other than rectangles, thick lines,
unapplied redaction marks, white text on a bare page, inkless text, metadata, attachments, earlier
revisions, and an explicit "not fully checked" result. It is also a single program without
Python.

## Review on real files

A separate AI reviewer ran the first version on 45 public downloads: laws, court papers, forms,
standards, scientific papers, data sheets, scans. One of them could not be read at all. The same
files after the fixes, by kind:

| Kind | Before | After | Counts as a finding now |
|---|---|---|---|
| `covered_text` | 74 | 20 | yes |
| `invisible_text` | 190 | 190 | yes |
| `text_outside_page` | not checked | 60 | yes |
| `hidden_description` | not checked | 18 | yes |
| `earlier_revision` | 10 | 10 | yes |
| `attachment` | 11 | 7 | yes |
| `personal_metadata` | in `metadata` | 50 | yes |
| `repeated_label` | in `covered_text` | 60 | no |
| `alternative_text` | not checked | 463 | no |
| `metadata` | 184 | 308 | no; now includes dates and program names |

| Exit code | Before | After |
|---|---|---|
| 0 | 3 | 9 |
| 1 | 40 | 34 |
| 2 | 2 | 2 |

Four attachment findings were form data (XFA), wrongly described as forgotten files. Most covered
text was one properly redacted report, whose tool drew a bar, a label on it, and the same bar
again. Fifteen findings are left in that report; those looked at are pieces of labels under bars
of a different size, not secrets.

These counts are not an accuracy measurement: nobody established what every file really hides, and
the same files were used to make the fixes.

## The web page (0.2.0)

The page runs the same code, compiled to WebAssembly. `web/test.mjs` compares the module's JSON and
text output with the command-line program, byte for byte:

| Files | Identical |
|---|---|
| The corpus and the example letter | 18 of 18 |
| PDFs from other programs | 5 of 5 |
| The 45 public downloads from the review | 45 of 45, 355 findings |
| Encrypted files, revisions 2, 3, 4 and 6, with and without an opening password | 10 of 10 |
| Empty, random, cut-off and altered files | 123 of 123 |

On the corpus, the five PDFs and the 45 downloads (67 files), the program gives the same output as 0.1.0.

A second review by an AI agent, before publication, found two faults, both fixed since:

- A file cut off in the middle of an appended update counted as complete, in 0.1.0 and on the page,
  although the text of the update was still in it. The reader stops at the last end marker. Unread
  data after that marker is now reported as not fully checked. None of the 67 files above has any.
- On the page, files encrypted with revision 3 or 4 made the checker crash, so the page said "Could
  not check this file" without the reason. It now gives the same answer as the program.
- While testing that, files with the encryption dictionary inside the trailer turned out to be reported
  as having no pages. They are now called encrypted.

Tried in one browser only, the Chromium inside the Claude desktop app: at desktop and phone width,
light and dark, and with the server switched off after loading. Dropping a file was simulated with a
script. Firefox, Safari, real phones and screen readers were not tried.
