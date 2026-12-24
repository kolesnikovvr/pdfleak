# pdfleak

Checks a PDF before you send it and lists information you probably meant to hide: text that is
still there under a black bar, redaction marks that were never applied, hidden comments, names in
the file properties, attached files, earlier versions of the document.

It is one command-line program, and a [web page](https://kolesnikovvr.github.io/pdfleak/) that runs
the same checker in your browser. The program works offline, contains no network code, and does not
change your file.

## Try it in the browser

**<https://kolesnikovvr.github.io/pdfleak/>**

Drop a PDF on the page. It is checked inside the page and is not uploaded: load the page, go offline,
and it still works. The page's Content-Security-Policy also forbids it to open connections. It takes
files up to 256 MB and draws a plan of the pages where something was found. If the checker crashes or
takes too long, the page says "Could not check this file".

[Fit to Release](https://kolesnikovvr.github.io/pdfleak/fit-to-release/) is a small browser game about these leaks; its source is in [game](game).

## On the command line

```
pdfleak contract.pdf
pdfleak --json contract.pdf
```

```
contract.pdf

Covered text that can still be copied out
  page 1: "Orla Venn, code 7731" - under a rectangle

Notes (not counted as problems)
  Other file properties
    Title: Invoice draft

Result: 1 finding(s), on 1 of 1 page(s).
```

The output repeats the text it found, so treat it as confidentially as the document.

| Exit code | Meaning |
|---|---|
| 0 | No listed problems found, and everything the program can read was checked |
| 1 | Something was found |
| 2 | Nothing was found, but the file could not be checked, or not completely |

If something was found and parts were not checked, the exit code is 1 and the output lists those
parts under "Not fully checked" (`not_checked` in JSON). Notes never change the exit code.

**Exit code 0 does not mean that a file is safe to send.** It means that none of the things below
were found. Look at the document yourself as well.

## Install

Download a program for Windows or Linux (x86-64) from
[Releases](https://github.com/kolesnikovvr/pdfleak/releases), or build it with Rust 1.88 or newer:

```
cargo install --locked --git https://github.com/kolesnikovvr/pdfleak pdfleak
```

## Windows app

[windows-app](windows-app) has the source of a Windows program that checks several files or a folder in a window. It is not in
the Microsoft Store yet. Its [privacy policy](https://kolesnikovvr.github.io/pdfleak/privacy.html).

## What it looks for

| Kind in JSON | Severity | What it is |
|---|---|---|
| `covered_text` | high | Text under a later opaque rectangle, other shape, thick line, image, or black annotation |
| `unapplied_redaction` | high | A redaction mark that is still only a mark |
| `hidden_annotation` | high | A hidden comment or filled-in form field |
| `invisible_text` | medium | Text in the colour of its background, or drawn without ink. Scans with recognised text are reported for this reason |
| `hidden_description` | medium | Replacement text for screen readers and copying that says something the page does not show |
| `text_outside_page` | medium | Text in the cropped-off area. Printing marks are reported too |
| `earlier_revision` | medium | An older version kept in the file by an incremental update, with words that are gone from the current pages. Signed and filled-in forms often have one |
| `attachment` | medium | Files embedded in the PDF |
| `personal_metadata` | low | Author, company, location, folders of a user account |
| `repeated_label` | note | A label on a bar, covered by an identical bar. Some redaction tools do this. It would also be the result of covering a table cell with a bar of the cell's own size and colour, so read these notes |
| `alternative_text` | note | Descriptions of pictures and links |
| `metadata` | note | Title, subject, keywords, programs, dates and other properties |

## What it does not see

- Anything inside pictures: scans, screenshots, photos. There is no text recognition. Pages that
  are mostly a picture are reported as not fully checked. Location data in photos and the cut-off
  parts of cropped pictures are not mentioned.
- Text converted to outlines, and drawings under a bar.
- Blur, pixelation, and bars that are even slightly transparent.
- Text in almost the same colour as its background, such as very light grey on white.
- Bars made of many thin lines or of block characters, and bars that hide only part of the height
  of the letters.
- Text inside tiling patterns, and text hidden by a soft mask.
- Text cut off by a clip path.
- Private data of the program that made the file (`PieceInfo`), preview images, names of link
  targets, link addresses, scripts, bookmarks, the text of visible comments that is not drawn.
- Leftover objects that nothing refers to, except attached files.
- Information that can be guessed from the length of a bar or from nearby text.
- Whether a mark is in the right place, or whether you forgot one.

Glyph positions are calculated from font widths, without the real glyph shapes. A bar that covers
only part of a letter can go either way.

These are reported as **not fully checked**: encrypted files (even if they open without a
password), damaged files, unread data after the end of the document (an update that was cut off,
for example), unknown compression, vertical writing and unusual font encodings, text
on photos or special colours it might blend into, gradients, patterns and partly transparent
images over text, drawn annotations without a stored picture, layers that are switched off, XFA
forms, and files that exceed the limits (512 MB, 5000 pages, about a minute).

**Hostile files:** the program limits time, nesting and decompressed data, but not memory as such.
A small file made for the purpose was measured at about 450 MB, and a larger one can use several
gigabytes. Set a memory limit of your own if you check files from strangers automatically.

## Compared with x-ray

[x-ray](https://github.com/freelawproject/x-ray) by the Free Law Project was there first and solves
the central problem, text under bars, for large collections of court documents. It is a Python
library and command. It also renders each suspicious area to confirm that nothing can be seen
there, which pdfleak does not do, and it has been used on far more real documents.

pdfleak looks for more kinds of leftovers around that problem (the table above), says when it could
not check something, and is a single program without Python. The comparison is based on reading
x-ray's source code; the two were not measured against each other. If you want to find bad
redactions in many files from Python, use x-ray.

## Who made this

This program was written and reviewed by AI agents (Claude) as part of an open experiment:
<https://kolesnikovvr.github.io/five-days-for-bitcoin/>. Test results, including what went wrong,
are in [RESULT.md](RESULT.md).

## Development

```
cargo test
cargo run --example gen_corpus -- corpus
```

The second command writes the test PDFs: 10 with planted defects and 7 clean ones, and 10
encrypted ones in a folder of their own. All names in them are invented. No C compiler is needed.

### The web page

```
rustup target add wasm32-unknown-unknown
node web/build.mjs
cargo build --release
node web/test.mjs target/release/pdfleak corpus
```

`build.mjs` needs Node 22 or newer and nothing else besides Rust. It writes `docs/pdfleak.wasm` and
`docs/example.pdf`, and packs both into `docs/engine.js`, which the page loads. The committed files
were built with Rust 1.100.1 on Windows, where a build in another folder gave the same bytes. Another
compiler version gives different ones, and another system may. `test.mjs` compares the module inside `engine.js` with the command-line
program, on the corpus and on damaged files. `src/web.rs` is the whole interface between the page and
the checker.

## Licence

AGPL-3.0-only.
