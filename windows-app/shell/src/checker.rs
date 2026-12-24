//! Checks one file in a process of its own. The process gets an open file and no path, may use a
//! limited amount of memory, and is stopped after a while. Whatever goes wrong with it, a crash
//! included, ends as "not checked".
use pdfleak::output::{as_json, as_text, as_view};
use pdfleak::{Limits, Report, check_with_sketches};
use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::{File, Metadata};
use std::io::{Read, Write};
use std::mem::{ManuallyDrop, size_of};
use std::os::windows::{fs::MetadataExt, io::AsRawHandle, io::FromRawHandle, process::CommandExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, ExitProcess};

pub const CHECK: &str = "--check-standard-input";
pub const CHECK_EXAMPLE: &str = "--check-example";
/// The name to print in the reports.
const NAME: &str = "PDFLEAK_REPORT_NAME";
const MARK: &[u8] = b"pdfleak1";
const EXAMPLE: &[u8] = include_bytes!("../../../docs/example.pdf");

/// The same limit as on the command line.
const MAX_FILE: u64 = 512 << 20;
const MAX_ANSWER: u64 = 512 << 20;

/// Running out of memory ends the process at once. Rust's own way would count as a crash, and
/// Windows could then keep, or send, a copy of memory with the document in it.
struct Memory;
#[global_allocator]
static MEMORY: Memory = Memory;

fn given(at: *mut u8) -> *mut u8 {
    if at.is_null() {
        unsafe { ExitProcess(9) };
    }
    at
}
// SAFETY: everything is passed on to the system's allocator.
unsafe impl GlobalAlloc for Memory {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        given(unsafe { System.alloc(l) })
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        given(unsafe { System.alloc_zeroed(l) })
    }
    unsafe fn dealloc(&self, at: *mut u8, l: Layout) {
        unsafe { System.dealloc(at, l) }
    }
    unsafe fn realloc(&self, at: *mut u8, l: Layout, size: usize) -> *mut u8 {
        given(unsafe { System.realloc(at, l, size) })
    }
}

/// Tells whether a file is still the one that was checked. A change that keeps the size and both
/// times goes unnoticed.
#[derive(Clone, Copy, PartialEq)]
pub struct Stamp {
    size: u64,
    written: u64,
    created: u64,
}

impl Stamp {
    fn new(about: &Metadata) -> Stamp {
        Stamp {
            size: about.file_size(),
            written: about.last_write_time(),
            created: about.creation_time(),
        }
    }

    pub fn of(path: &Path) -> Option<Stamp> {
        Some(Stamp::new(&std::fs::metadata(path).ok()?))
    }
}

/// The same result in three forms: for the window, and as the command line prints it.
pub struct Outcome {
    pub view: String,
    pub text: String,
    pub json: String,
}

pub fn not_checked(name: &str, reason: &str) -> Outcome {
    let report = Report::not_checked(reason);
    Outcome {
        view: as_view(&report, &[], false),
        text: as_text(name, &report),
        json: as_json(name, &report),
    }
}

// ---------- inside the process that checks ----------

pub fn work(example: bool) -> ! {
    // No crash window and no crash report.
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    std::panic::set_hook(Box::new(|_| {}));
    let name = std::env::var(NAME).unwrap_or_default();
    // SAFETY: the handle stays open until the process ends.
    let input =
        ManuallyDrop::new(unsafe { File::from_raw_handle(std::io::stdin().as_raw_handle()) });
    let before = if example {
        None
    } else {
        input.metadata().ok().map(|m| Stamp::new(&m))
    };
    let changed = move || !example && input.metadata().ok().map(|m| Stamp::new(&m)) != before;
    let outcome = match read_input(example) {
        Ok(data) => examine(data, &name, example, changed),
        Err(reason) => not_checked(&name, &reason),
    };
    let mut out = std::io::stdout().lock();
    let mut done = out.write_all(MARK);
    for part in [&outcome.view, &outcome.text, &outcome.json] {
        done = done
            .and_then(|()| out.write_all(&(part.len() as u64).to_le_bytes()))
            .and_then(|()| out.write_all(part.as_bytes()));
    }
    let done = done.and_then(|()| out.flush());
    unsafe { ExitProcess(if done.is_ok() { 0 } else { 1 }) }
}

fn read_input(example: bool) -> Result<Vec<u8>, String> {
    if example {
        return Ok(EXAMPLE.to_vec());
    }
    let mut data = Vec::new();
    std::io::stdin()
        .lock()
        .take(MAX_FILE + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("the file could not be read: {e}"))?;
    if data.len() as u64 > MAX_FILE {
        return Err("the file is larger than 512 MB".into());
    }
    Ok(data)
}

/// As on the command line: a thread with a large stack, and a time limit.
fn examine(
    data: Vec<u8>,
    name: &str,
    words: bool,
    changed: impl Fn() -> bool + Send + 'static,
) -> Outcome {
    let limits = Limits::default();
    let patience = limits.time + Duration::from_secs(30);
    let (sender, receiver) = mpsc::channel();
    let own = name.to_owned();
    let thread = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let (mut report, sketches) = check_with_sketches(&data, &limits);
            if changed() {
                report.gaps.insert(
                    0,
                    "the file was changed while it was being checked, so check it again".into(),
                );
            }
            let _ = sender.send(Outcome {
                view: as_view(&report, &sketches, words),
                text: as_text(&own, &report),
                json: as_json(&own, &report),
            });
        });
    if let Err(e) = thread {
        return not_checked(name, &format!("could not start: {e}"));
    }
    receiver.recv_timeout(patience).unwrap_or_else(|e| {
        not_checked(
            name,
            match e {
                mpsc::RecvTimeoutError::Timeout => "checking took too long",
                mpsc::RecvTimeoutError::Disconnected => "the file made the checker fail",
            },
        )
    })
}

// ---------- inside the process with the window ----------

/// Limits the memory of the checking process, and ends it together with this one.
struct Cage(HANDLE);

impl Cage {
    fn around(child: &Child) -> windows::core::Result<Cage> {
        let mut memory = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        unsafe {
            GlobalMemoryStatusEx(&mut memory)?;
            let cage = Cage(CreateJobObjectW(None, None)?);
            let mut rules = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            rules.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            rules.BasicLimitInformation.ActiveProcessLimit = 1;
            rules.ProcessMemoryLimit = (memory.ullTotalPhys / 5 * 3).max(2 << 30) as usize;
            SetInformationJobObject(
                cage.0,
                JobObjectExtendedLimitInformation,
                &rules as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
            AssignProcessToJobObject(cage.0, HANDLE(child.as_raw_handle()))?;
            Ok(cage)
        }
    }
}

impl Drop for Cage {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// `path` is `None` for the built-in example.
/// Also returns what the file looked like when it was opened.
pub fn check(path: Option<&Path>, name: &str, cancel: &AtomicBool) -> (Outcome, Option<Stamp>) {
    let mut stamp = None;
    let result =
        attempt(path, name, cancel, &mut stamp).unwrap_or_else(|reason| not_checked(name, &reason));
    (result, stamp)
}

fn attempt(
    path: Option<&Path>,
    name: &str,
    cancel: &AtomicBool,
    stamp: &mut Option<Stamp>,
) -> Result<Outcome, String> {
    let unopened = |e: std::io::Error| format!("the file could not be opened: {e}");
    let mut size = 0;
    let input = match path {
        Some(path) => {
            let file = File::open(path).map_err(unopened)?;
            let about = file.metadata().map_err(unopened)?;
            if !about.is_file() {
                return Err("it is not a file".into());
            }
            *stamp = Some(Stamp::new(&about));
            size = about.len();
            if size > MAX_FILE {
                return Err("the file is larger than 512 MB".into());
            }
            Stdio::from(file)
        }
        None => Stdio::null(),
    };
    let start = |e: std::io::Error| format!("the checker could not start: {e}");
    let mut child = Command::new(std::env::current_exe().map_err(start)?)
        .arg(if path.is_some() { CHECK } else { CHECK_EXAMPLE })
        .env(NAME, name)
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .map_err(start)?;
    let cage = Cage::around(&child);
    if let Err(e) = cage {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("the checker could not start: {e}"));
    }

    let output = child.stdout.take().expect("it is a pipe");
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut answer = Vec::new();
        let read = output.take(MAX_ANSWER).read_to_end(&mut answer);
        let _ = sender.send(read.map(|_| answer));
    });
    // The process stops itself after 90 seconds. Reading a large file from a slow disk or
    // network comes on top.
    let end = Instant::now() + Duration::from_secs(120 + size / (2 << 20));
    let answer = loop {
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(answer) => break answer.map_err(|_| "the checker failed".to_string()),
            Err(_) if cancel.load(Ordering::SeqCst) => {
                break Err("cancelled before the check was finished".into());
            }
            Err(_) if Instant::now() > end => break Err("checking took too long".into()),
            Err(_) => {}
        }
    };
    if answer.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    let answer = answer?;
    if !status.is_ok_and(|s| s.success()) {
        return Err("the file made the checker fail".into());
    }
    unpack(&answer).ok_or_else(|| "the checker gave no complete answer".into())
}

fn unpack(answer: &[u8]) -> Option<Outcome> {
    let mut rest = answer.strip_prefix(MARK)?;
    let mut part = || {
        let (size, after) = rest.split_first_chunk::<8>()?;
        let (text, after) =
            after.split_at_checked(usize::try_from(u64::from_le_bytes(*size)).ok()?)?;
        rest = after;
        String::from_utf8(text.to_vec()).ok()
    };
    let outcome = Outcome {
        view: part()?,
        text: part()?,
        json: part()?,
    };
    rest.is_empty().then_some(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_incomplete_answer_is_no_answer() {
        let mut whole = MARK.to_vec();
        for part in ["{}", "text", "json"] {
            whole.extend((part.len() as u64).to_le_bytes());
            whole.extend(part.as_bytes());
        }
        assert_eq!(unpack(&whole).unwrap().text, "text");
        for end in 0..whole.len() {
            assert!(unpack(&whole[..end]).is_none());
        }
        whole.push(0);
        assert!(unpack(&whole).is_none());
        let mut huge = MARK.to_vec();
        huge.extend(u64::MAX.to_le_bytes());
        assert!(unpack(&huge).is_none());
    }
}
