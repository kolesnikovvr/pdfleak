//! The files the user chose, and their results. The page asks for them by number.
use crate::checker::{self, Outcome, Stamp};
use pdfleak::output::clean;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf, absolute};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use windows::Win32::System::SystemInformation::GetLocalTime;

const MAX_FILES: usize = 1000;
/// Folder entries looked at for one choice, so that choosing a whole disk ends some time.
const MAX_ENTRIES: usize = 200_000;
/// Offline, recall on open, recall on data access: the content is not on this computer.
const ELSEWHERE: u32 = 0x1000 | 0x4_0000 | 0x40_0000;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Waiting,
    Checking,
    Done,
}

struct Item {
    id: u64,
    /// `None` for the built-in example.
    path: Option<PathBuf>,
    name: String,
    /// How many parts of the path to show, counted from the end, if that is enough to tell files apart.
    parts: usize,
    label: String,
    state: State,
    /// Changes when the file is to be checked again, so that an old result is not taken for the new one.
    turn: u64,
    /// Set for files that are listed but must not be read.
    refused: Option<&'static str>,
    result: Option<Outcome>,
    summary: Value,
    /// Local time at which the check began.
    checked: String,
    stamp: Option<Stamp>,
    outdated: Option<&'static str>,
}

/// Something that was chosen but is not in the list. It stays until the list is emptied, or until
/// the same folder is searched again.
struct Omission {
    folder: Option<PathBuf>,
    text: String,
}

struct List {
    items: Vec<Item>,
    omissions: Vec<Omission>,
    /// Searches through folders that are still running.
    searching: usize,
    next: u64,
    messages: Vec<Message>,
}

struct Message {
    text: String,
    /// Notices are said once. Everything else is sent again to a page that starts.
    notice: bool,
}

static LIST: Mutex<List> = Mutex::new(List {
    items: Vec::new(),
    omissions: Vec::new(),
    searching: 0,
    next: 1,
    messages: Vec::new(),
});
static WORK: Condvar = Condvar::new();
/// Stops the check that is running.
static CANCEL: AtomicBool = AtomicBool::new(false);
static REFRESHING: AtomicBool = AtomicBool::new(false);

fn list() -> MutexGuard<'static, List> {
    LIST.lock().unwrap_or_else(|broken| broken.into_inner())
}

fn now() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// "1 folder" or "3 folders".
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The last parts of a path, or all of it if it has no more than that.
fn tail(path: &Path, parts: usize) -> String {
    let all: Vec<_> = path.components().collect();
    // A drive alone would be two parts, "C:" and "\\".
    if parts + 1 >= all.len() {
        return path.display().to_string();
    }
    all[all.len() - parts..]
        .iter()
        .collect::<PathBuf>()
        .display()
        .to_string()
}

impl Item {
    fn view(&self) -> Value {
        let state = match self.state {
            State::Waiting => "waiting",
            State::Checking => "checking",
            State::Done => "done",
        };
        json!({
            "id": self.id, "name": self.name, "label": self.label, "path": self.shown_path(), "example": self.path.is_none(),
            "state": state, "summary": self.summary, "checked": self.checked, "outdated": self.outdated,
        })
    }

    fn shown_path(&self) -> Option<String> {
        self.path.as_ref().map(|p| p.display().to_string())
    }

    fn reset(&mut self) {
        if self.state == State::Checking {
            CANCEL.store(true, Ordering::SeqCst);
        }
        self.turn += 1;
        self.state = State::Waiting;
        self.result = None;
        self.summary = Value::Null;
        self.checked.clear();
        self.stamp = None;
        self.outdated = None;
    }
}

impl List {
    fn send(&mut self, text: String, notice: bool) {
        self.messages.push(Message { text, notice });
        crate::wake();
    }

    fn tell(&mut self, message: Value) {
        self.send(message.to_string(), false);
    }

    fn omitted(&self) -> Vec<&str> {
        self.omissions.iter().map(|o| o.text.as_str()).collect()
    }

    /// Tells the page what is around the list: omissions and running searches.
    fn tell_around(&mut self) {
        let message =
            json!({ "type": "around", "omitted": self.omitted(), "searching": self.searching });
        self.tell(message);
    }

    fn omit(&mut self, folder: Option<&Path>, text: String) {
        if !self.omissions.iter().any(|o| o.text == text) {
            self.omissions.push(Omission {
                folder: folder.map(Path::to_path_buf),
                text,
            });
        }
    }

    fn add(
        &mut self,
        path: Option<PathBuf>,
        parts: usize,
        refused: Option<&'static str>,
    ) -> Option<u64> {
        let same = |a: &Path, b: &Path| a.as_os_str().eq_ignore_ascii_case(b.as_os_str());
        let old = self.items.iter_mut().find(|i| match (&i.path, &path) {
            (Some(a), Some(b)) => same(a, b),
            (None, None) => true,
            _ => false,
        });
        if let Some(item) = old {
            item.reset();
            item.refused = refused;
            return Some(item.id);
        }
        if self.items.len() >= MAX_FILES {
            return None;
        }
        let id = self.next;
        self.next += 1;
        let name = match &path {
            Some(path) => path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            ),
            None => "Example letter (invented)".into(),
        };
        self.items.push(Item {
            id,
            path,
            label: name.clone(),
            name,
            parts,
            state: State::Waiting,
            turn: 0,
            refused,
            result: None,
            summary: Value::Null,
            checked: String::new(),
            stamp: None,
            outdated: None,
        });
        Some(id)
    }

    /// Shows as much of each path as it takes to tell the files apart. Returns what changed.
    fn relabel(&mut self) -> Vec<u64> {
        let mut parts: Vec<usize> = self.items.iter().map(|i| i.parts).collect();
        let labels = loop {
            let labels: Vec<String> = self
                .items
                .iter()
                .zip(&parts)
                .map(|(i, n)| {
                    i.path
                        .as_ref()
                        .map_or_else(|| i.name.clone(), |p| tail(p, *n))
                })
                .collect();
            let mut same: HashMap<String, Vec<usize>> = HashMap::new();
            for (at, label) in labels.iter().enumerate() {
                same.entry(label.to_lowercase()).or_default().push(at);
            }
            let mut grown = false;
            for at in same.into_values().filter(|group| group.len() > 1).flatten() {
                if self.items[at]
                    .path
                    .as_ref()
                    .is_some_and(|p| parts[at] < p.components().count())
                {
                    parts[at] += 1;
                    grown = true;
                }
            }
            if !grown {
                break labels;
            }
        };
        let mut changed = Vec::new();
        for (item, label) in self.items.iter_mut().zip(labels) {
            if item.label != label {
                item.label = label;
                changed.push(item.id);
            }
        }
        changed
    }
}

pub fn take_messages() -> Vec<String> {
    std::mem::take(&mut list().messages)
        .into_iter()
        .map(|m| m.text)
        .collect()
}

/// Everything the page needs after it was loaded. Notices from before that are kept.
pub fn greet(restarted: bool) {
    let mut list = list();
    let items: Vec<Value> = list.items.iter().map(Item::view).collect();
    let start = json!({
        "type": "start", "items": items, "omitted": list.omitted(), "searching": list.searching,
        "restarted": restarted, "version": env!("CARGO_PKG_VERSION"),
    });
    list.messages.retain(|m| m.notice);
    list.messages.insert(
        0,
        Message {
            text: start.to_string(),
            notice: false,
        },
    );
    crate::wake();
}

pub fn notice(text: &str) {
    list().send(json!({ "type": "notice", "text": text }).to_string(), true);
}

/// Notes that something chosen was not checked, for as long as the list lasts.
pub fn leave_out(text: &str) {
    let mut list = list();
    list.omit(None, text.into());
    list.tell_around();
}

pub fn send_result(id: u64) {
    let mut list = list();
    let found = list
        .items
        .iter()
        .find(|i| i.id == id)
        .and_then(|i| i.result.as_ref());
    if let Some(result) = found {
        // The view is JSON already.
        let message = format!(
            "{{\"type\":\"result\",\"id\":{id},\"view\":{}}}",
            result.view
        );
        list.send(message, false);
    }
}

/// Stops the running check and gives up the waiting ones.
pub fn cancel() {
    let mut list = list();
    CANCEL.store(true, Ordering::SeqCst);
    let mut changed = Vec::new();
    for item in &mut list.items {
        if item.state == State::Waiting {
            finish(
                item,
                checker::not_checked(&item.name, "cancelled before the check was started"),
            );
            changed.push(item.view());
        }
    }
    list.tell(json!({ "type": "items", "items": changed }));
}

pub fn clear() {
    let mut list = list();
    CANCEL.store(true, Ordering::SeqCst);
    list.items.clear();
    list.omissions.clear();
    list.tell(json!({ "type": "cleared" }));
    list.tell_around();
}

pub fn add_example() {
    let mut list = list();
    match list.add(None, 1, None) {
        Some(id) => announce(&mut list, vec![id]),
        None => {
            list.omit(
                None,
                format!("The example was not opened, because the list holds {MAX_FILES} files."),
            );
            list.tell_around();
        }
    }
}

pub fn check_again(id: u64) {
    let mut list = list();
    if let Some(item) = list.items.iter_mut().find(|i| i.id == id) {
        item.reset();
        // Chosen by itself, so a file that is only online may be fetched.
        item.refused = None;
        announce(&mut list, vec![id]);
    }
}

fn announce(list: &mut List, ids: Vec<u64>) {
    let mut changed = list.relabel();
    changed.extend(&ids);
    let items: Vec<Value> = list
        .items
        .iter()
        .filter(|i| changed.contains(&i.id))
        .map(Item::view)
        .collect();
    list.tell(json!({ "type": "items", "items": items, "select": ids.first() }));
    WORK.notify_all();
}

/// What the page is told about a finished file in the list; the whole result is sent when asked for.
fn finish(item: &mut Item, result: Outcome) {
    let view: Value = serde_json::from_str(&result.view).unwrap_or_default();
    item.summary = json!({
        "pages": view["pages"],
        "found": view["found"],
        "unread": view["not_checked"].as_array().map_or(1, Vec::len),
    });
    item.state = State::Done;
    item.result = Some(result);
}

/// Looks whether checked files are still the same, on a thread of its own. `None` means all files.
pub fn refresh(only: Option<u64>) {
    if only.is_none() && REFRESHING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        compare(only);
        if only.is_none() {
            REFRESHING.store(false, Ordering::SeqCst);
        }
    });
}

fn compare(only: Option<u64>) {
    let checked: Vec<_> = list()
        .items
        .iter()
        .filter(|i| i.state == State::Done && only.is_none_or(|id| id == i.id))
        .filter_map(|i| Some((i.id, i.turn, i.path.clone()?, i.stamp?)))
        .collect();
    // The disk is asked without holding the list, since it can be slow.
    let found: Vec<_> = checked
        .into_iter()
        .map(|(id, turn, path, stamp)| {
            let outdated = match Stamp::of(&path) {
                Some(same) if same == stamp => None,
                Some(_) => Some("the file has changed since it was checked"),
                None => Some("the file is no longer there or cannot be opened"),
            };
            (id, turn, outdated)
        })
        .collect();
    let mut list = list();
    let mut changed = Vec::new();
    for (id, turn, outdated) in found {
        if let Some(item) = list.items.iter_mut().find(|i| i.id == id && i.turn == turn)
            && item.outdated != outdated
        {
            item.outdated = outdated;
            changed.push(item.view());
        }
    }
    if !changed.is_empty() {
        list.tell(json!({ "type": "items", "items": changed }));
    }
}

/// Adds files, and the PDFs in folders. Looking through folders can take a while, so this has a
/// thread of its own.
pub fn add(paths: Vec<PathBuf>) {
    let mut around = list();
    around.searching += 1;
    around.tell_around();
    drop(around);
    std::thread::spawn(move || {
        let mut files = Vec::new();
        let mut searches = Vec::new();
        for path in paths {
            let path = absolute(&path).unwrap_or(path);
            if path.is_dir() {
                searches.push(Search::through(path));
            } else {
                files.push(path);
            }
        }
        let mut list = list();
        let mut ids = Vec::new();
        let mut left_out = Vec::new();
        for path in files {
            let name = tail(&path, 1);
            match list.add(Some(path), 1, None) {
                Some(id) => ids.push(id),
                None => left_out.push(name),
            }
        }
        if !left_out.is_empty() {
            let text = format!(
                "{} left out, because the list holds {MAX_FILES}. Not checked: {}.",
                count(left_out.len(), "chosen file was", "chosen files were"),
                some(&left_out)
            );
            list.omit(None, text);
        }
        for search in searches {
            search.enlist(&mut list, &mut ids);
        }
        list.searching -= 1;
        list.tell_around();
        if !ids.is_empty() {
            announce(&mut list, ids);
        }
    });
}

/// The first names of a list, and how many more there are.
fn some(names: &[String]) -> String {
    let more = names.len().saturating_sub(20);
    let first = names[..names.len() - more].join("; ");
    if more == 0 {
        first
    } else {
        format!("{first}; and {more} more")
    }
}

struct Search {
    folder: PathBuf,
    files: Vec<(PathBuf, Option<&'static str>)>,
    entries: usize,
    links: usize,
    unread: Vec<String>,
    stopped: bool,
}

impl Search {
    fn through(folder: PathBuf) -> Search {
        let mut search = Search {
            folder,
            files: Vec::new(),
            entries: 0,
            links: 0,
            unread: Vec::new(),
            stopped: false,
        };
        search.look();
        search
            .files
            .sort_by_cached_key(|f| f.0.to_string_lossy().to_lowercase());
        search
    }

    fn look(&mut self) {
        let mut open = vec![self.folder.clone()];
        while let Some(folder) = open.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                self.unread.push(folder.display().to_string());
                continue;
            };
            for entry in entries {
                self.entries += 1;
                if self.entries > MAX_ENTRIES {
                    self.stopped = true;
                    return;
                }
                let Ok(entry) = entry else {
                    self.unread.push(format!("a part of {}", folder.display()));
                    continue;
                };
                let path = entry.path();
                let Ok(about) = entry.metadata() else {
                    self.unread.push(path.display().to_string());
                    continue;
                };
                let pdf = path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
                if about.is_symlink() {
                    self.links += 1;
                } else if about.is_dir() {
                    open.push(path);
                } else if pdf {
                    let away = about.file_attributes() & ELSEWHERE != 0;
                    let refused = away.then_some("the file is not stored on this computer, only online. Choose it by itself to fetch and check it");
                    self.files.push((path, refused));
                }
            }
        }
    }

    fn enlist(self, list: &mut List, ids: &mut Vec<u64>) {
        list.omissions
            .retain(|o| o.folder.as_ref() != Some(&self.folder));
        // Names begin with the chosen folder.
        let above = self.folder.components().count().saturating_sub(1);
        let mut notes = Vec::new();
        if self.files.is_empty() && self.unread.is_empty() && !self.stopped {
            notes.push("no PDF files were found in this folder.".to_string());
        }
        let mut left_out = 0;
        for (path, refused) in self.files {
            let parts = path.components().count() - above;
            match list.add(Some(path), parts, refused) {
                Some(id) => ids.push(id),
                None => left_out += 1,
            }
        }
        if left_out > 0 {
            notes.push(format!(
                "{} left out and not checked, because the list holds {MAX_FILES}.",
                count(left_out, "PDF was", "PDFs were")
            ));
        }
        if self.stopped {
            notes.push("the folder is very large and was not searched to the end. PDFs in the rest were not checked.".into());
        }
        if !self.unread.is_empty() {
            let what = count(self.unread.len(), "folder or file", "folders or files");
            notes.push(format!(
                "{what} could not be opened, so any PDFs there were not checked: {}.",
                some(&self.unread)
            ));
        }
        if self.links > 0 {
            notes.push(format!(
                "{} not followed.",
                count(
                    self.links,
                    "link to another place was",
                    "links to other places were"
                )
            ));
        }
        for note in notes {
            list.omit(
                Some(&self.folder),
                format!("{}: {note}", self.folder.display()),
            );
        }
    }
}

/// Checks one file after the other, for as long as the program runs.
pub fn work() {
    let mut guard = list();
    loop {
        let Some(item) = guard.items.iter_mut().find(|i| i.state == State::Waiting) else {
            guard = WORK
                .wait(guard)
                .unwrap_or_else(|broken| broken.into_inner());
            continue;
        };
        item.state = State::Checking;
        item.checked = now();
        CANCEL.store(false, Ordering::SeqCst);
        let (id, turn, path, name, refused) = (
            item.id,
            item.turn,
            item.path.clone(),
            item.name.clone(),
            item.refused,
        );
        let view = item.view();
        guard.tell(json!({ "type": "items", "items": [view] }));
        drop(guard);

        let (result, stamp) = match refused {
            Some(reason) => (checker::not_checked(&name, reason), None),
            None => checker::check(path.as_deref(), &name, &CANCEL),
        };
        guard = list();
        if let Some(item) = guard
            .items
            .iter_mut()
            .find(|i| i.id == id && i.turn == turn)
        {
            finish(item, result);
            item.stamp = stamp;
            let view = item.view();
            guard.tell(json!({ "type": "items", "items": [view] }));
            // It may have been replaced in the meantime.
            refresh(Some(id));
        }
    }
}

// ---------- reports to save ----------

/// A name to suggest, and whether there is anything to save. `id` 0 means all files.
pub fn suggestion(id: u64) -> Option<String> {
    let list = list();
    if id == 0 {
        let ready = list.searching == 0
            && !list.items.is_empty()
            && list.items.iter().all(|i| i.result.is_some());
        return ready.then(|| "pdfleak report".into());
    }
    let item = list
        .items
        .iter()
        .find(|i| i.id == id && i.result.is_some())?;
    let name = Path::new(&item.name)
        .file_stem()?
        .to_string_lossy()
        .into_owned();
    // Characters that reorder text could make the name look like another one.
    let name: String = name
        .chars()
        .filter(|c| clean(&c.to_string()).chars().count() == 1)
        .take(100)
        .collect();
    Some(format!("{name} - pdfleak report"))
}

pub fn is_listed(path: &Path) -> bool {
    list().items.iter().any(|i| {
        i.path
            .as_ref()
            .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
    })
}

const ABOUT: &str = "This report repeats text found in the documents, and it has the full paths of the files, which can include names. \
     Treat it as confidentially as the documents. It lists what was found. It does not say that a file is safe to send.";

/// The report on one file, or on all of them and on what was left out (`id` 0).
pub fn report(id: u64, as_json: bool) -> String {
    compare((id != 0).then_some(id));
    let list = list();
    let done = list
        .items
        .iter()
        .filter(|i| id == 0 || i.id == id)
        .filter_map(|i| Some((i, i.result.as_ref()?)));
    let omitted = if id == 0 { list.omitted() } else { Vec::new() };
    if as_json {
        let files: Vec<String> = done
            .map(|(item, result)| {
                format!(
                    "{{\n\"path\": {},\n\"checked_at\": {},\n\"outdated\": {},\n\"result\": {}\n}}",
                    json!(item.shown_path()),
                    json!(item.checked),
                    json!(item.outdated),
                    result.json.trim_end()
                )
            })
            .collect();
        return format!(
            "{{\n\"program\": {},\n\"about\": {},\n\"left_out\": {},\n\"files\": [\n{}\n]\n}}\n",
            json!(concat!("pdfleak-app ", env!("CARGO_PKG_VERSION"))),
            json!(ABOUT),
            json!(omitted),
            files.join(",\n")
        );
    }
    let mut out = format!(
        "pdfleak report ({} {})\n\n{ABOUT}\n",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION")
    );
    if !omitted.is_empty() {
        out.push_str("\nLEFT OUT, and not checked as the text says:\n");
        for text in omitted {
            out.push_str(&format!("  {}\n", clean(text)));
        }
    }
    for (item, result) in done {
        out.push_str("\n----------------------------------------\n\n");
        if let Some(path) = item.shown_path() {
            out.push_str(&format!("Path: {}\n", clean(&path)));
        }
        if !item.checked.is_empty() {
            out.push_str(&format!("Checked: {}\n", item.checked));
        }
        if let Some(why) = item.outdated {
            out.push_str(&format!(
                "OUT OF DATE: {why}. The result below is about the earlier file.\n"
            ));
        }
        out.push_str(&for_people(&result.text));
    }
    out
}

/// The command line's text, without its advice on options that the window does not have.
fn for_people(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let line = match line.strip_suffix(" more; --json lists all") {
            Some(start) if start.trim_start().starts_with("... and ") => {
                format!("{start} more; a report saved as JSON lists all")
            }
            _ if line.starts_with("Result: ") => line.replace(
                "; see the README.",
                "; see About and limits in the program.",
            ),
            _ => line.to_string(),
        };
        out.push_str(&line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_with_the_same_name_can_be_told_apart() {
        let mut list = List {
            items: Vec::new(),
            omissions: Vec::new(),
            searching: 0,
            next: 1,
            messages: Vec::new(),
        };
        for path in [
            r"C:\x\same\a.pdf",
            r"C:\y\same\a.pdf",
            r"C:\same\a.pdf",
            r"C:\x\b.pdf",
        ] {
            list.add(Some(path.into()), 1, None);
        }
        list.relabel();
        let labels: Vec<&str> = list.items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            labels,
            [r"x\same\a.pdf", r"y\same\a.pdf", r"C:\same\a.pdf", "b.pdf"]
        );
    }
}
