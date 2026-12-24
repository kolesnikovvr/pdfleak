"""Takes the drawing of results from pdfleak's web page, so that both show the same.

web/view.js and web/style.css are written by this script; index.html, app.js and app.css are the
app's own. Every replacement must match exactly once, so a changed page stops the build.
"""
import pathlib

HERE = pathlib.Path(__file__).resolve().parent
PAGE = HERE.parent / "docs"
WEB = HERE / "web"

PATCHES = [
    # The app has no such button, and must not move the focus out of the list of files.
    ('  $("again").hidden = example;\n', ""),
    ('  $("result").focus({ preventScroll: true });\n  reveal();\n', ""),
    ("more; the command-line program lists all.", "more; a report saved as JSON lists all."),
    ('''    $("caption").append(" ");
    const link = add($("caption"), "a", "", "Download the letter");
    link.href = "example.pdf";
    link.download = "pdfleak-example.pdf";
    $("caption").append(" and try copying the bars in your own viewer.");
''', ""),
    ("  if (example) {\n  }\n", ""),
]


def between(text, start, end):
    if text.count(start) != 1 or text.count(end) != 1:
        raise SystemExit(f"app.js has changed around {start!r} or {end!r}")
    return text[text.index(start):text.index(end)]


def main():
    page = (PAGE / "app.js").read_text("utf-8")
    text = between(page, "const FIRST = 20;", "const $ =") + between(page, "const add =", "const bytes =")
    text += between(page, "const count =", "let engine;") + between(page, "function show(", "function example()")
    for old, new in PATCHES:
        if text.count(old) != 1:
            raise SystemExit(f"app.js: expected exactly one match for {old[:60]!r}")
        text = text.replace(old, new)
    head = "// Written by prepare_web.py from docs/app.js. Do not edit.\n\"use strict\";\n"
    (WEB / "view.js").write_bytes((head + text.rstrip() + "\n").encode())
    style = (PAGE / "style.css").read_text("utf-8")
    (WEB / "style.css").write_bytes(("/* Copied by prepare_web.py from docs. Do not edit. */\n" + style).encode())


if __name__ == "__main__":
    main()
