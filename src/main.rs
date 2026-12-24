use pdfleak::output::{as_json, as_text, clean};
use pdfleak::{Limits, Report, check};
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
