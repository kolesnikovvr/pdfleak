# pdfleak for Windows

The checker of [pdfleak](../README.md) in a window of its own: drop PDFs or a folder, see a list of files, what was found in
each, and a plan of the page. Offline, free, AGPL-3.0-only. It is **not in the Microsoft Store yet**, and there is no signed
download; for now you can build it yourself.

## Build

On Windows 11, with Python 3.11 or newer, Rust 1.88 or newer and the Windows SDK:

```
python build.py
```

This writes `out/program/pdfleak-app.exe`, which runs as it is, next to `WebView2Loader.dll`, and an unsigned test package
in `out/dist`. `python build.py --help` shows how to give the package its real identity.

## How it works

- `shell/` is the program. `checker.rs` checks each file in a second process with a memory and time limit, `list.rs` keeps
  the files and results, `main.rs` has the window and the dialogs.
- `web/` is what the window shows. `prepare_web.py` takes the drawing of results from `../docs`, so that the web page and
  the app show the same.
- The page cannot use the network and cannot name a file to open. Text from PDFs is never treated as HTML.

## Tests

After a build, compare the app with the command-line program (`cargo build --release` in the folder above):

```
cargo run --example gen_corpus -- corpus
python windows-app/tests/same_as_cli.py target/release/pdfleak.exe SCRATCH_FOLDER corpus
```

`cargo test` works in `shell/` after a build, with the variable `RC` set to the path of `rc.exe`.

Made by AI agents (Claude), like the rest of pdfleak. Privacy: <https://kolesnikovvr.github.io/pdfleak/privacy.html>
