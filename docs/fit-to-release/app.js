// The page: shows a file, collects decisions, asks the Rust module to build and open it.
"use strict";
const $ = (id) => document.getElementById(id);
const el = (tag, props = {}, ...children) => {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
};
// All projects of this site share one storage, so the name starts with the project.
const KEY = "fit-to-release:progress";
const TOOLS = [
  [1, "Draw a black bar"],
  [2, "Cut the text out"],
  [3, "Cut, and write [withheld]"],
];
const DONE = ["", ", covered with a bar", ", cut out", ", replaced with a label"];

let wasm, game, now, tool = null, pieces = [], parts = [], leaks = new Set();
let saved = { at: 0, files: {} };

/** What is stored, without anything that this page could not have written. */
function stored() {
  const good = { at: 0, files: {} };
  const data = JSON.parse(localStorage.getItem(KEY));
  const count = game.levels.length;
  if (Number.isInteger(data?.at) && data.at >= 0 && data.at < count) good.at = data.at;
  for (let n = 0; n < count; n += 1) {
    const one = data?.files?.[n];
    if (!one || typeof one !== "object") continue;
    good.files[n] = {
      tries: Number.isInteger(one.tries) && one.tries > 0 ? one.tries : 0,
      done: one.done === true,
      work: fits(n, one.work) ? one.work : null,
    };
  }
  return good;
}
function fits(n, work) {
  const { pieces: size, parts: list, label } = game.levels[n];
  if (typeof work !== "string" || !/^[0-3]+\.[0-2]*$/.test(work)) return false;
  const [a, b] = work.split(".");
  return a.length === size && (label || !a.includes("3")) && b.length === list.length
    && list.every((part, i) => Number(b[i]) < part.options.length);
}
/** Reads again before writing, so that another tab's finished files are kept. */
function save(change = () => {}) {
  try { saved = stored(); } catch { /* Storage is off or damaged: go on with what we have. */ }
  saved.at = now;
  change(saved.files[now] ??= { tries: 0, done: false, work: null });
  try { localStorage.setItem(KEY, JSON.stringify(saved)); } catch { /* Play on without it. */ }
}
const keepWork = () => save((mine) => { mine.work = `${pieces.join("")}.${parts.join("")}`; });

async function start() {
  const env = {
    now: () => performance.now(),
    random: (at, n) => crypto.getRandomValues(new Uint8Array(wasm.memory.buffer, at >>> 0, n >>> 0)),
  };
  const bytes = Uint8Array.from(atob(ENGINE), (c) => c.charCodeAt(0));
  wasm = (await WebAssembly.instantiate(bytes, { env })).instance.exports;
  game = JSON.parse(new TextDecoder().decode(call(0, "")));
}
function call(what, text) {
  const data = new TextEncoder().encode(text);
  const at = wasm.game_alloc(data.length) >>> 0;
  new Uint8Array(wasm.memory.buffer, at, data.length).set(data);
  const out = wasm.game(what, at, data.length) >>> 0;
  const length = new DataView(wasm.memory.buffer).getUint32(out, true);
  return new Uint8Array(wasm.memory.buffer, out + 4, length).slice();
}
const state = () => `${now}:${pieces.join("")}.${parts.join("")}`;
const file = () => game.levels[now];

function open(n, focus = true) {
  now = n;
  save();
  const [a, b] = (saved.files[n].work ?? `${file().start.join("")}.${"0".repeat(file().parts.length)}`).split(".");
  pieces = [...a].map(Number);
  parts = [...b].map(Number);
  leaks.clear();
  tool = null;
  $("said").textContent = "";
  $("title").textContent = file().title;
  $("story").textContent = file().story;
  $("hide").replaceChildren(...file().hide.map((h) => el("li", { textContent: h })));
  $("keep").textContent = file().keep;
  $("result").replaceChildren();
  drawFiles();
  drawTools();
  drawSheet();
  drawRegister();
  drawParts();
  if (focus) {
    $("title").focus({ preventScroll: true });
    scrollTo(0, 0);
  }
}

function drawFiles() {
  $("files").replaceChildren(...game.levels.map((level, n) => {
    const done = saved.files[n]?.done;
    const button = el("button", { type: "button", textContent: n + 1, className: done ? "done" : "" });
    button.setAttribute("aria-label", `File ${n + 1}, ${level.title}${done ? ", released" : ""}`);
    if (n === now) button.setAttribute("aria-current", "true");
    button.onclick = () => open(n);
    return button;
  }));
}

function radios(name, options, chosen, change) {
  return el("div", { className: "options" }, ...options.map(([value, text]) => {
    const input = el("input", { type: "radio", name, value, checked: value === chosen });
    input.onchange = () => change(value);
    return el("label", {}, input, text);
  }));
}

function drawTools() {
  const tools = TOOLS.filter(([id]) => id < 3 || file().label);
  $("tools").replaceChildren(
    el("legend", { textContent: "Pick a tool, then tap the words. Tap again to undo." }),
    radios("tool", tools, tool, (id) => { tool = id; $("said").textContent = ""; }),
  );
}

function drawSheet() {
  const crop = file().parts.findIndex((p) => p.kind === "crop");
  const lines = [];
  let strip = false;
  for (const line of file().lines) {
    if (line.when && parts[line.when[0]] !== line.when[1]) continue;
    if (line.outside && parts[crop] === 0) continue;
    if (line.outside && !strip) {
      strip = true;
      lines.push(el("p", { className: "cut-line", textContent: "This strip was cropped off" }));
    }
    const row = el("p", { className: line.head ? "head" : line.outside ? "strip" : "" });
    line.chunks.forEach((text, i) => row.append(piece(line.start + i, text, line.marks[i])));
    lines.push(row);
  }
  file().parts.forEach((part, i) => {
    if (part.kind === "comment" && parts[i] === 1) lines.push(el("p", { textContent: part.text }));
  });
  $("sheet").replaceChildren(...lines);
}

function piece(id, text, mark) {
  const applied = mark !== null && parts[mark] === 1;
  const how = applied ? 2 : pieces[id];
  const names = ["piece", ["", "cover", "cut", "label"][how]];
  const marked = mark !== null && parts[mark] === 0;
  if (marked) names.push("marked");
  if (leaks.has(id)) names.push("leak");
  const shown = how === 3 && !leaks.has(id) ? game.withheld : text;
  const button = el("button", { type: "button", className: names.join(" ").trim() }, el("span", { textContent: shown }));
  button.setAttribute("aria-label", text + DONE[how] + (marked ? ", marked for redaction" : "") + (leaks.has(id) ? ", still found" : ""));
  button.setAttribute("aria-pressed", String(how > 0));
  button.onclick = () => {
    if (applied) {
      $("said").textContent = "An applied mark has cut this text out. Change the mark below to undo it.";
      return;
    }
    if (!tool) {
      $("said").textContent = "Pick a tool first.";
      return;
    }
    pieces[id] = pieces[id] === tool ? 0 : tool;
    $("said").textContent = `${text}: ${["readable again", "covered with a bar", "cut out", "replaced with a label"][pieces[id]]}`;
    changed();
    button.isConnected || $("sheet").querySelector(`[data-id="${id}"]`)?.focus();
  };
  button.dataset.id = id;
  return button;
}

/** After any change the old verdict no longer applies. */
function changed() {
  keepWork();
  leaks.clear();
  $("result").replaceChildren();
  drawSheet();
}

function drawRegister() {
  const list = file().register;
  $("register").hidden = !list;
  // It scrolls sideways on narrow screens, so the keyboard must reach it.
  $("register").tabIndex = list ? 0 : -1;
  if (!list) return $("register").replaceChildren();
  const cells = (row, tag) => el("tr", {}, ...row.map((c) => el(tag, { textContent: c })));
  $("register").replaceChildren(el("table", {},
    el("caption", { textContent: "The public staff list, which the other side has too" }),
    el("thead", {}, cells(list.columns, "th")),
    el("tbody", {}, ...list.rows.map((r) => cells(r, "td")))));
}

function drawParts() {
  $("inside").hidden = !file().parts.length;
  $("parts").replaceChildren(...file().parts.map((part, i) => el("fieldset", { className: "part" },
    el("legend", { textContent: part.title }),
    el("pre", { textContent: part.text }),
    radios(`part${i}`, part.options.map((text, n) => [n, text]), parts[i], (value) => { parts[i] = value; changed(); }))));
}

const OVER = ["too_much", "missing", "stray_mark"];
function release() {
  let problems, listed;
  try {
    ({ problems, listed } = JSON.parse(new TextDecoder().decode(call(1, state()))));
    if (!problems) throw new Error("bad state");
  } catch {
    $("result").replaceChildren(el("p", { textContent: "The checker stopped. Reload the page; your finished files are kept." }));
    return;
  }
  save((mine) => {
    if (!mine.done) mine.tries += 1;
    mine.done ||= problems.length === 0;
  });
  leaks = new Set(problems.filter((p) => p.piece !== null && !OVER.includes(p.kind)).map((p) => p.piece));
  drawSheet();
  if (problems.length) showProblems(problems); else showClean(saved.files[now], listed);
  drawFiles();
  $("result").focus({ preventScroll: true });
  $("result").scrollIntoView({ block: "nearest" });
}

function showProblems(problems) {
  const leaked = problems.filter((p) => !OVER.includes(p.kind)).length;
  const over = problems.length - leaked;
  const say = [];
  if (leaked) say.push(`They found ${leaked === 1 ? "a leak" : `${leaked} leaks`}.`);
  if (over) say.push(`${over === 1 ? "One thing" : `${over} things`} should have stayed readable.`);
  $("result").replaceChildren(
    el("h2", { textContent: say.join(" ") }),
    el("ul", {}, ...problems.map((p, i) => el("li", { className: OVER.includes(p.kind) ? "over" : "" },
      el("strong", { textContent: `${p.title}: ` }), el("q", { textContent: p.text }),
      // The same reason twice in a row is said once.
      ...(p.why === problems[i - 1]?.why ? [] : [el("p", { textContent: p.why })]),
      el("small", { textContent: p.engine ? "Found by pdfleak in your PDF" : "Found by reading" })))),
    el("p", { textContent: "Change what you need and release it again." }),
    keepFile(),
  );
}

function keepFile() {
  const button = el("button", { type: "button", className: "quiet", textContent: "Save this PDF" });
  button.onclick = () => {
    const url = URL.createObjectURL(new Blob([call(2, state())], { type: "application/pdf" }));
    el("a", { href: url, download: `fit-to-release-${now + 1}.pdf` }).click();
    setTimeout(() => URL.revokeObjectURL(url), 10000);
  };
  return button;
}

function showClean(mine, listed) {
  const left = game.levels.findIndex((_, n) => !saved.files[n]?.done);
  const following = !saved.files[now + 1]?.done && now + 1 < game.levels.length ? now + 1 : left;
  $("result").replaceChildren(
    el("h2", { textContent: mine.tries === 1 ? "Released. They found no secrets, at the first try." : `Released after ${mine.tries} tries. They found no secrets.` }),
    el("p", { textContent: file().lesson }),
    ...(listed.length ? [el("p", { textContent: `If you check the saved PDF with pdfleak, it will still list ${listed.join(" and ")}. That is right: they are attached, and they are allowed to stay. The checker reports what is in the file; you decide whether it belongs there.` })] : []),
  );
  if (following >= 0) {
    const next = el("button", { type: "button", className: "next", textContent: `Open file ${following + 1}` });
    next.onclick = () => open(following);
    $("result").append(next);
  } else {
    const first = game.levels.filter((_, n) => saved.files[n].tries === 1).length;
    $("result").append(
      el("p", { textContent: `That was the last one. You released ${game.levels.length} files, ${first} of them at the first try.` }),
      el("p", {}, "Now try a real one: ",
        el("a", { href: "../", textContent: "check your own PDF with pdfleak" }),
        ". It is free and does not upload your file."));
  }
  $("result").append(keepFile());
}

$("release").onclick = release;
$("reset").onclick = () => {
  save((mine) => { mine.work = null; });
  open(now);
};
// Another tab finished something.
addEventListener("storage", (event) => {
  if (event.key !== KEY || !game) return;
  try { saved = stored(); } catch { return; }
  drawFiles();
});
start().then(() => {
  try { saved = stored(); } catch { /* Storage is off or damaged: start fresh. */ }
  open(saved.at, false);
}).catch(() => {
  $("story").textContent = "This browser could not start the game. It needs WebAssembly.";
  $("release").disabled = true;
});
