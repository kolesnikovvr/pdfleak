use pdfleak::{Finding, Kind, Limits, Report, Severity, check, page_list};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Duration;

const HELP: &str = "\
pdfleak - look for text and data left in a PDF that you probably meant to hide

Usage: pdfleak [--json] <file.pdf>

Exit codes:
  0  no listed problems found, and everything this program can read was checked
  1  something was found
  2  nothing was found, but the file could not be checked, or not completely

When something was found AND parts were not checked, the exit code is 1; the
parts are listed under \"Not fully checked\" (\"not_checked\" in JSON). Notes, such
as the title or the program that made the file, never change the exit code.

Exit code 0 does not mean that the file is safe to send.
";

const MAX_FILE: u64 = 512 << 20;
const MAX_SNIPPET: usize = 120;

fn main() -> ExitCode {
    let (mut json, mut file, mut only_files) = (false, None, false);
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("--") if !only_files => only_files = true,
            Some("--json") if !only_files => json = true,
            Some("--help" | "-h") if !only_files => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("--version" | "-V") if !only_files => {
                println!("pdfleak {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            Some(s) if s.starts_with('-') && !only_files => {
                eprintln!("unknown option {}\n\n{HELP}", clean(s));
                return ExitCode::from(2);
            }
            _ if file.is_some() => {
                eprintln!("only one file at a time\n\n{HELP}");
                return ExitCode::from(2);
            }
            _ => file = Some(std::path::PathBuf::from(arg)),
        }
    }
    let Some(file) = file else {
        eprint!("{HELP}");
        return ExitCode::from(2);
    };

    let report = run(&file);
    let name = file.display().to_string();
    let output = if json {
        as_json(&name, &report)
    } else {
        as_text(&name, &report)
    };
    // A closed pipe is not worth a panic.
    let _ = std::io::stdout().write_all(output.as_bytes());
    ExitCode::from(report.exit_code())
}

/// Reads and checks the file on a thread of its own, so that a panic, deep recursion or an
/// endless loop inside a library ends as "not checked".
fn run(file: &std::path::Path) -> Report {
    match std::fs::metadata(file) {
        Ok(m) if m.len() > MAX_FILE => {
            return Report::not_checked("the file is larger than 512 MB");
        }
        Ok(_) => {}
        Err(e) => return Report::not_checked(format!("the file could not be opened: {e}")),
    }
    let data = match std::fs::read(file) {
        Ok(data) => data,
        Err(e) => return Report::not_checked(format!("the file could not be opened: {e}")),
    };
    std::panic::set_hook(Box::new(|_| {}));
    let limits = Limits::default();
    let patience = limits.time + Duration::from_secs(30);
    let (sender, receiver) = mpsc::channel();
    let worker = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let _ = sender.send(check(&data, &limits));
        });
    if let Err(e) = worker {
        return Report::not_checked(format!("could not start: {e}"));
    }
    receiver.recv_timeout(patience).unwrap_or_else(|e| {
        Report::not_checked(match e {
            mpsc::RecvTimeoutError::Timeout => "checking took too long",
            mpsc::RecvTimeoutError::Disconnected => "the file made the checker fail",
        })
    })
}

/// Characters that could move the cursor, change colours or reorder text.
fn unsafe_to_print(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{061C}')
}

fn clean(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if unsafe_to_print(c) {
            out.push_str(&format!("\\u{{{:X}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

fn snippet(text: &str) -> String {
    let short: String = text.chars().take(MAX_SNIPPET).collect();
    let more = if short.len() < text.len() { "..." } else { "" };
    format!("{}{more}", clean(&short))
}

/// Text of the first item, detail, pages and number of equal items.
type Group<'a> = (&'a str, &'a str, BTreeSet<usize>, usize);

fn group<'a>(items: &[&'a Finding]) -> Vec<Group<'a>> {
    let mut places: BTreeMap<(String, &str), usize> = BTreeMap::new();
    let mut groups: Vec<Group> = Vec::new();
    for f in items {
        let mut key = f.text.clone();
        // Printing marks outside the page differ only in page numbers and times.
        if f.kind == Kind::TextOutsidePage {
            key.retain(|c| !c.is_ascii_digit());
        }
        let at = *places.entry((key, &f.detail)).or_insert_with(|| {
            groups.push((&f.text, &f.detail, BTreeSet::new(), 0));
            groups.len() - 1
        });
        groups[at].2.extend(f.page);
        groups[at].3 += 1;
    }
    groups
}

fn as_text(name: &str, report: &Report) -> String {
    let mut out = format!("{}\n", clean(name));
    let mut kinds: BTreeMap<Kind, Vec<&Finding>> = BTreeMap::new();
    for f in &report.items {
        kinds.entry(f.kind).or_default().push(f);
    }
    let mut noted = false;
    for (kind, items) in &kinds {
        let note = kind.severity() == Severity::Note;
        if note && !noted {
            out.push_str("\nNotes (not counted as problems)\n");
            noted = true;
        }
        let shift = if note { "  " } else { "" };
        let most = if note { 8 } else { 20 };
        let groups = group(items);
        let lead = if note { "" } else { "\n" };
        out.push_str(&format!("{lead}{shift}{}\n", kind.heading()));
        for (text, detail, pages, count) in groups.iter().take(most) {
            let mut place = Vec::new();
            if !pages.is_empty() {
                place.push(page_list(pages));
            }
            if *count > 1 {
                place.push(format!("{count} times"));
            }
            let place = if place.is_empty() {
                String::new()
            } else {
                format!("{}: ", place.join(", "))
            };
            let quoted = match (text.is_empty(), kind) {
                (true, _) => String::new(),
                (false, Kind::Metadata | Kind::PersonalMetadata) => snippet(text),
                _ => format!("\"{}\"", snippet(text)),
            };
            out.push_str(&format!("{shift}  {place}{quoted}"));
            // The same explanation for a whole list is only needed once.
            if !detail.is_empty() && !matches!(kind, Kind::Metadata | Kind::PersonalMetadata) {
                let dash = if quoted.is_empty() { "" } else { " - " };
                out.push_str(&format!("{dash}{}", clean(detail)));
            }
            out.push('\n');
        }
        if groups.len() > most {
            let more = groups.len() - most;
            out.push_str(&format!("{shift}  ... and {more} more; --json lists all\n"));
        }
    }
    if !report.gaps.is_empty() {
        out.push_str("\nNot fully checked\n");
        for gap in report.gaps.iter().take(20) {
            out.push_str(&format!("  {}\n", clean(gap)));
        }
        if report.gaps.len() > 20 {
            let more = report.gaps.len() - 20;
            out.push_str(&format!("  ... and {more} more; --json lists all\n"));
        }
    }
    let found = report.findings().count();
    let unread = if report.gaps.is_empty() {
        ""
    } else {
        " Not everything was checked."
    };
    out.push_str(&match (found, report.gaps.is_empty()) {
        (0, true) => format!(
            "\nResult: no listed problems found on {} page(s). Pictures and outlines are not read; see the README.\n",
            report.pages
        ),
        (0, false) => {
            "\nResult: nothing found, but the file could not be checked completely.\n".into()
        }
        (n, _) => {
            let pages: BTreeSet<_> = report.findings().filter_map(|f| f.page).collect();
            let place = if pages.is_empty() {
                String::new()
            } else {
                format!(", on {} of {} page(s)", pages.len(), report.pages)
            };
            format!("\nResult: {n} finding(s){place}.{unread}\n")
        }
    });
    out
}

fn as_json(name: &str, report: &Report) -> String {
    let status = match (report.gaps.is_empty(), report.pages) {
        (true, _) => "complete",
        (false, 0) => "not_checked",
        (false, _) => "partial",
    };
    let item = |f: &Finding| {
        json!({
            "page": f.page,
            "kind": f.kind.name(),
            "severity": f.kind.severity().name(),
            "text": f.text,
            "detail": f.detail,
        })
    };
    let value = json!({
        "file": name,
        "checked": status,
        "exit_code": report.exit_code(),
        "pages": report.pages,
        "findings": report.findings().map(item).collect::<Vec<_>>(),
        "notes": report.notes().map(item).collect::<Vec<_>>(),
        "not_checked": report.gaps,
    });
    let text = serde_json::to_string_pretty(&value).unwrap_or_default();
    // serde_json escapes only the ASCII control characters.
    let mut out = String::new();
    for c in text.chars() {
        if c != '\n' && unsafe_to_print(c) {
            out.push_str(&format!("\\u{:04x}", c as u32));
        } else {
            out.push(c);
        }
    }
    out.push('\n');
    out
}
