# Changelog

## 0.2.1

- Windows: the program no longer needs the Visual C++ runtime. Without it, earlier versions did not start.
- The Linux program is built on Ubuntu 22.04 so that it runs with older versions of glibc.
- No change in what is checked or how it is reported.

## 0.2.0

- New: a [web page](https://kolesnikovvr.github.io/pdfleak/) that runs the same checker in the browser,
  without uploading the file.
- Fixed: a PDF cut off in the middle of an appended update counted as completely checked. Unread data
  after the end of the document is now listed under "Not fully checked", and the exit code is 2 if
  nothing else was found.
- Otherwise the command-line program gives the same results and output as 0.1.0.
- Library: findings carry their position on the page, and `check_with_sketches` returns a plan of the
  pages. The text and JSON output moved from the program into the library.

## 0.1.0

- First version.
