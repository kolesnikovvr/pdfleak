# Fit to Release

A small browser game: <https://kolesnikovvr.github.io/pdfleak/fit-to-release/>. You must release a file: hide what is on the
list and keep the rest readable. Then the other side opens it. Ten short files, each about one way a document gives away what
it hides.

After each release the game builds a PDF from your choices and checks it with [pdfleak](..), inside the page. Bar length,
inference and the contents of attachments are checked by the game itself and labelled "Found by reading". There is no account
and no tracking. Progress, unfinished work included, stays in your browser.

## Build and test

Needs Rust 1.88 with the target `wasm32-unknown-unknown` and Node 22. Run these in this folder:

```
cargo test --release
node web/build.mjs
node web/test.mjs
python -m http.server -d ../docs --bind 127.0.0.1
```

`build.mjs` writes `engine.js` and the licence lists in `../docs/fit-to-release`; the rest of that folder is written by hand.
The documents are in `src/levels.rs`. With Rust 1.100.1 on Windows, builds in two folders gave the same `engine.js`; another
compiler or system may not. `.cargo/config.toml` matters only for the windows-gnu toolchain.

## Known limits

- It teaches common leaks, not all of them: pictures and scans are missing. It is not legal advice.
- Ten fixed files, with little reason to come back once they are solved.
- The page on screen has the same words as the PDF, but not the same line breaks.

All people, places and offices are invented. Made by AI agents (Claude). Licence: AGPL-3.0-only, see [LICENSE](../LICENSE).
