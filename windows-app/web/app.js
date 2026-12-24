// The window around the results. It asks for files by number; the program opens them.
// Everything that comes from a PDF or a file name is inserted as text.
"use strict";

const $ = (id) => document.getElementById(id);
const ask = (what, id) => {
  // What was said about the last request would be wrong about this one.
  if (what !== "result" && what !== "start") $("notice").hidden = true;
  chrome.webview.postMessage({ ask: what, id });
};

const files = new Map(); // id -> { name, label, path, example, state, summary, checked, outdated, row }
let omitted = [];
let searching = 0;
let chosen = null;
let shown = null; // { report, example, at }, used by view.js
let lit = true;

function say(text) {
  $("status").textContent = text;
}

/** Empties the result, so that an old one is never taken for another file's. */
function clear(source, verdict, remark = "") {
  shown = null;
  $("report").replaceChildren();
  $("surface").replaceChildren();
  $("surface").classList.remove("on");
  $("turn").hidden = true;
  $("caption").textContent = "";
  $("sheet-title").textContent = "";
  $("source").textContent = source;
  $("verdict").textContent = verdict;
  $("remark").textContent = remark;
  $("cancel").hidden = true;
  $("when").textContent = "";
  $("outdated").hidden = true;
  $("result").scrollTop = 0;
}

const hopeless = ({ pages, found, unread }) => pages === 0 && found === 0 && unread > 0;

function describe(file) {
  const { found, unread } = file.summary ?? {};
  if (file.state === "waiting") return [["", "Waiting"]];
  if (file.state === "checking") return [["", "Checking"]];
  if (hopeless(file.summary)) return [["hole", "Could not check this file"]];
  const lines = [];
  if (found) lines.push(["hit", `${count(found, "thing", "things")} still in the file`]);
  if (unread) lines.push(["hole", found ? "Not fully checked" : "Nothing found, not fully checked"]);
  if (!lines.length) lines.push(["", "None of the listed problems found"]);
  return lines;
}

/** The folders in front of the name, as many as are needed to tell files apart. */
function folders({ name, label }) {
  return label.endsWith(name) ? label.slice(0, label.length - name.length) : "";
}

function draw_row(file) {
  file.row.replaceChildren();
  add(file.row, "b", "", plain(file.name));
  if (folders(file)) add(file.row, "span", "", `in ${plain(folders(file))}`);
  file.row.title = plain(file.path ?? file.name);
  if (file.outdated) add(file.row, "span", "hole", "Out of date. At the time of the check:");
  for (const [kind, text] of describe(file)) add(file.row, "span", kind, text);
}

function update({ items, select }) {
  for (const item of items) {
    let file = files.get(item.id);
    if (!file) {
      file = { row: null };
      files.set(item.id, file);
      file.row = add(add($("rows"), "li"), "button", "row");
      file.row.type = "button";
      file.row.tabIndex = -1;
      file.row.dataset.id = item.id;
    }
    Object.assign(file, item);
    draw_row(file);
  }
  layout();
  if (select) choose(select);
  else if (items.some((item) => item.id === chosen)) look();
}

function layout() {
  const all = [...files.values()];
  const any = all.length > 0 || omitted.length > 0 || searching > 0;
  const side = all.length > 1 || omitted.length > 0 || searching > 0;
  $("start").hidden = any;
  $("work").hidden = !any;
  $("side").hidden = !side;
  $("work").classList.toggle("many", side);
  const done = all.filter((f) => f.state === "done");
  const running = done.length < all.length;
  const old = all.filter((f) => f.outdated).length;
  const parts = [`${done.length.toLocaleString("en")} of ${count(all.length, "file", "files")} looked at.`];
  const found = done.filter((f) => f.summary.found).length;
  const holes = done.filter((f) => f.summary.unread).length;
  if (done.length) parts.push(`Something found in ${found}.`, `Not checked, or not fully: ${holes}.`);
  if (old) parts.push(`Out of date: ${old}.`);
  if (omitted.length) parts.push("Not everything you chose is in the list, see below.");
  if (searching) parts.push("Still looking for PDFs in what you chose.");
  $("tally").textContent = parts.join(" ");
  $("omitted").hidden = omitted.length === 0;
  $("save-all").disabled = running || searching > 0 || all.length === 0;
  $("save").hidden = files.get(chosen)?.state !== "done";
  if (all.length > 1 && !running && layout.running) say(`All files looked at. ${parts.slice(1).join(" ")}`);
  layout.running = running;
  if (all.length === 0 && any) {
    clear("", searching ? "Looking for PDFs" : "No PDF was checked");
  }
}

/** What was chosen but is not in the list stays in view, and is part of the report on all files. */
function around(data) {
  const more = data.omitted.length > omitted.length;
  omitted = data.omitted;
  searching = data.searching;
  $("omitted").querySelector("ul").replaceChildren();
  for (const text of omitted) add($("omitted").querySelector("ul"), "li", "", plain(text));
  layout();
  if (more) say(`Left out: ${omitted.at(-1)}`);
}

function choose(id) {
  chosen = id;
  for (const file of files.values()) {
    const now = file.id === id;
    file.row.tabIndex = now ? 0 : -1;
    if (now) file.row.setAttribute("aria-current", "true");
    else file.row.removeAttribute("aria-current");
  }
  files.get(id).row.scrollIntoView({ block: "nearest" });
  look();
}

/** Shows the state of the chosen file, and asks for its result if there is one. */
function look() {
  const file = files.get(chosen);
  $("save").hidden = file.state !== "done";
  if (file.state === "done") {
    clear(plain(file.path ?? file.name), "Loading the result");
    ask("result", chosen);
    return;
  }
  clear(plain(file.path ?? file.name), file.state === "checking" ? "Checking" : "Waiting to be checked");
  $("cancel").textContent = files.size > 1 ? "Cancel all" : "Cancel";
  $("cancel").hidden = false;
  say($("verdict").textContent);
}

function result({ id, view }) {
  const file = files.get(id);
  if (id !== chosen || file?.state !== "done") return;
  const source = file.example ? "Example: an invented letter" : plain(file.path ?? file.name);
  try {
    show(view, source, file.example);
  } catch {
    clear(source, "Could not show the result", "This says nothing about what is in the file. Save the report to read it.");
  }
  $("when").textContent = file.checked ? `Checked ${file.checked}` : "";
  $("outdated").hidden = !file.outdated;
  if (file.outdated) {
    $("outdated-why").textContent = `It is about an earlier state: ${file.outdated}.`;
    $("verdict").textContent = `Out of date: ${$("verdict").textContent}`;
    say($("verdict").textContent);
  }
  if (!shown?.report.sketches.length) $("sheet-title").textContent = "No drawing";
}

function empty() {
  files.clear();
  chosen = null;
  $("rows").replaceChildren();
  clear("", "");
  layout();
}

function notice(text) {
  $("notice-text").textContent = plain(text);
  $("notice").hidden = !text;
  say(text);
}

chrome.webview.addEventListener("message", ({ data }) => {
  if (data.type === "items") update(data);
  else if (data.type === "result") result(data);
  else if (data.type === "notice") notice(data.text);
  else if (data.type === "around") around(data);
  else if (data.type === "cleared") {
    empty();
    $("files").focus();
  } else if (data.type === "start") {
    $("version").textContent = data.version;
    empty();
    around(data);
    if (!data.items.length) return;
    // After a crash, do not walk into the same result again.
    update({ items: data.items, select: data.restarted ? undefined : data.items[0].id });
    if (data.restarted) {
      $("side").hidden = false;
      $("work").classList.add("many");
      files.values().next().value.row.tabIndex = 0;
      clear("", "Choose a file from the list");
      notice("The window had to be drawn again because a part of it failed. The list was kept.");
    }
  }
});

$("files").onclick = () => ask("files");
$("folder").onclick = () => ask("folder");
$("example").onclick = () => ask("example");
$("save").onclick = () => ask("save", chosen);
$("save-all").onclick = () => ask("save", 0);
$("again").onclick = () => {
  ask("again", chosen);
  $("result").focus({ preventScroll: true });
};
$("clear").onclick = () => ask("clear");
$("cancel").onclick = () => {
  ask("cancel");
  $("result").focus({ preventScroll: true });
};
$("notice-close").onclick = () => {
  $("notice").hidden = true;
  $("files").focus();
};
$("about-open").onclick = () => {
  $("about").showModal();
  $("about").scrollTop = 0;
};
$("about-close").onclick = () => $("about").close();
$("lit").onclick = () => light(true);
$("dark").onclick = () => light(false);
for (const [id, step] of [["before", -1], ["after", 1]]) {
  $(id).onclick = () => {
    shown.at += step;
    sheet();
    say($("sheet-title").textContent);
  };
}

$("rows").onclick = ({ target }) => {
  const row = target.closest(".row");
  if (row) choose(Number(row.dataset.id));
};
$("rows").onkeydown = (event) => {
  const ids = [...files.keys()];
  const at = ids.indexOf(chosen);
  const to = { ArrowUp: at - 1, ArrowDown: at + 1, Home: 0, End: ids.length - 1 }[event.key];
  if (to === undefined) return;
  event.preventDefault();
  const id = ids[Math.min(Math.max(to, 0), ids.length - 1)];
  choose(id);
  files.get(id).row.focus();
};
addEventListener("keydown", (event) => {
  if (!event.ctrlKey || event.altKey || event.shiftKey || $("about").open) return;
  if (event.code === "KeyO") ask("files");
  else if (event.code === "KeyS") $("save").hidden || ask("save", chosen);
  else return;
  event.preventDefault();
});

let hide = 0;
addEventListener("dragover", (event) => {
  event.preventDefault();
  if (!event.dataTransfer?.types.includes("Files")) return;
  $("drop").hidden = false;
  clearTimeout(hide);
  // dragover repeats while a file is held over the window.
  hide = setTimeout(() => ($("drop").hidden = true), 400);
});
addEventListener("drop", (event) => {
  event.preventDefault();
  $("drop").hidden = true;
  const dropped = event.dataTransfer?.files;
  if (!dropped?.length) return;
  try {
    chrome.webview.postMessageWithAdditionalObjects({ ask: "drop" }, dropped);
  } catch {
    // From an e-mail or an archive, for example. Then nothing of the drop was taken.
    notice("Something you dropped is not a file on this computer, so nothing was checked. Save it to a folder first.");
  }
});

ask("start");
