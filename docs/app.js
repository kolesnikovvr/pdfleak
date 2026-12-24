// The page around the checker. Everything that comes from a PDF is inserted as text.
"use strict";

const MAX_FILE = 256 * 1024 * 1024;
// The checker stops itself after a minute; this is for files that keep it from doing so.
const PATIENCE = 90_000;
const FIRST = 20;
const SVG = "http://www.w3.org/2000/svg";
const LEVELS = { high: "serious", medium: "look at it", low: "minor", note: "note, not counted as a problem" };

const $ = (id) => document.getElementById(id);
const add = (parent, tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  parent.append(node);
  return node;
};
const draw = (parent, tag, attributes, text) => {
  const node = document.createElementNS(SVG, tag);
  for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value);
  if (text !== undefined) node.textContent = text;
  parent.append(node);
  return node;
};
const bytes = (base64) => Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
const count = (n, one, many) => `${n.toLocaleString("en")} ${n === 1 ? one : many}`;
// Characters that reorder text could make a file name look like another one.
const plain = (name) => name.replace(/[\p{Cc}\p{Cf}\u2028\u2029]/gu, "\uFFFD");

let engine;
let workerUrl;
let job = null;
let shown = null; // { report, example, at }
let lit = true;

function say(text) {
  $("status").textContent = text;
}

function stop() {
  if (!job) return;
  job.worker.terminate();
  clearTimeout(job.timer);
  job = null;
}

/** Brings the verdict and the cancel button into view, on phones for example. */
function reveal() {
  const { top, bottom } = $("verdict").getBoundingClientRect();
  if (top < 0 || bottom > innerHeight - 80) $("result").scrollIntoView();
}

/** Empties the result, so that an old one is never taken for the new file's. */
function clear(source, verdict, remark = "") {
  shown = null;
  $("report").replaceChildren();
  $("surface").replaceChildren();
  $("surface").classList.remove("on");
  $("turn").hidden = true;
  $("caption").textContent = "";
  $("sheet-title").textContent = "Your file";
  $("source").textContent = source;
  $("verdict").textContent = verdict;
  $("remark").textContent = remark;
  $("cancel").hidden = true;
  $("again").hidden = false;
}

function fail(source, reason) {
  stop();
  clear(source, "Could not check this file", `${reason} This says nothing about what is in it.`);
  add($("surface"), "p", "wait", "Not checked");
  say("Could not check this file");
}

/** Checks the first of some files, and says so if there are more. */
function first(files) {
  if (files.length) start(files[0], files[0].name, false, files.length);
}

function start(file, name, example, total = 1) {
  stop();
  const others = total > 1 ? ` (only this one of ${total} files is checked)` : "";
  const source = example ? "Example: an invented letter" : plain(name) + others;
  if (file.size > MAX_FILE) {
    fail(source, "It is larger than 256 MB. The command-line program takes files up to 512 MB.");
    return;
  }
  clear(source, "Checking");
  add($("surface"), "p", "wait", "Checking");
  $("again").hidden = true;
  $("cancel").hidden = example;
  if (!example) {
    say("Checking the file");
    reveal();
  }
  const worker = new Worker(workerUrl);
  const mine = { worker, timer: 0 };
  job = mine;
  const end = (then) => {
    if (job !== mine) return;
    stop();
    then();
  };
  mine.timer = setTimeout(
    () => end(() => fail(source, "Checking took too long and was stopped.")),
    PATIENCE,
  );
  worker.onerror = (event) => {
    event.preventDefault();
    end(() => fail(source, "The file made the checker fail."));
  };
  worker.onmessage = ({ data }) =>
    end(() => {
      if (!data.report) {
        fail(source, data.failed);
        return;
      }
      try {
        show(data.report, source, example);
      } catch {
        fail(source, "The result could not be shown.");
      }
    });
  worker.postMessage({ module: engine, file, mode: example ? 1 : 0 });
}

function show(report, source, example) {
  const unread = report.not_checked;
  const nothingRead = report.pages === 0 && report.found === 0 && unread.length > 0;
  let verdict;
  let remark = "";
  if (nothingRead) {
    verdict = "Could not check this file";
  } else if (report.found) {
    verdict = `${count(report.found, "thing", "things")} still in the file`;
    if (report.found_pages) {
      remark = `On ${report.found_pages.toLocaleString("en")} of ${count(report.pages, "page", "pages")}. `;
    }
    if (!example) remark += "Treat this list as confidentially as the document.";
  } else if (unread.length) {
    verdict = "Nothing found, but not everything was checked";
  } else {
    verdict = `None of the listed problems found on ${count(report.pages, "page", "pages")}`;
    remark = "This does not mean that the file is safe to send. Pictures and outlines are not read, so look at it yourself too.";
  }
  clear(source, verdict, remark);
  $("again").hidden = example;
  shown = { report, example, at: 0 };

  if (unread.length) {
    const box = add($("report"), "section", "unread");
    add(box, "h3", "", "Not fully checked");
    list(add(box, "ul"), unread, (parent, gap) => add(parent, "li", "", gap));
  }
  for (const section of report.sections) kind(section);
  sheet();
  if (example) return;
  say(`${source}: ${verdict}.${unread.length && !nothingRead ? " Not fully checked." : ""}`);
  $("result").focus({ preventScroll: true });
  reveal();
}

/** Shows some entries, and the others on request. */
function list(parent, items, entry) {
  let done = 0;
  const next = (n) => {
    for (const item of items.slice(done, done + n)) entry(parent, item);
    done = Math.min(done + n, items.length);
  };
  next(FIRST);
  if (done === items.length) return;
  const button = document.createElement("button");
  button.type = "button";
  const label = () => (button.textContent = `Show more (${items.length - done} left)`);
  label();
  button.onclick = () => {
    const first = parent.children.length;
    next(100);
    label();
    const entered = parent.children[first];
    entered.tabIndex = -1;
    entered.focus();
    if (done === items.length) button.remove();
  };
  parent.after(button);
}

function kind(section) {
  const box = add($("report"), "section", `kind ${section.severity}`);
  const heading = add(box, "h3", "", section.heading);
  add(heading, "span", "level", ` (${LEVELS[section.severity]})`);
  const property = section.kind === "metadata" || section.kind === "personal_metadata";
  const items = add(box, "ul");
  list(items, section.groups, (parent, group) => {
    const item = add(parent, "li");
    if (group.text) add(item, "span", "said", group.text);
    const why = [group.place, property ? "" : group.detail].filter(Boolean).join(": ");
    const place = add(item, "div", "place");
    add(place, "span", "why", why);
    if (group.full) {
      const all = add(item, "details");
      add(all, "summary", "", group.cut ? "Show the first 20,000 characters" : "Show all of it");
      add(all, "p", "", group.full);
    }
    const first = group.areas.find((a) => shown.report.sketches.some((s) => s.page === a.page));
    if (first) {
      const button = add(place, "button", "find-it", "Show where");
      button.type = "button";
      button.setAttribute("aria-label", `Show where: ${group.text || section.heading}`);
      button.onclick = () => {
        shown.at = shown.report.sketches.findIndex((s) => s.page === first.page);
        light(true);
        sheet(group);
        $("surface").scrollIntoView({ block: "nearest" });
        say(`Marked on the drawing of page ${first.page}`);
      };
      item.onpointerenter = () => point(group);
      item.onpointerleave = () => point(null);
    }
  });
  if (section.total > section.groups.length) {
    add(box, "p", "why", `${section.total - section.groups.length} more; the command-line program lists all.`);
  }
}

function point(group) {
  for (const node of $("surface").querySelectorAll(".box")) {
    node.classList.toggle("now", node.group === group);
  }
}

function light(on) {
  lit = on;
  $("lit").setAttribute("aria-pressed", String(on));
  $("dark").setAttribute("aria-pressed", String(!on));
  const svg = $("surface").querySelector("svg");
  $("surface").classList.toggle("on", on && Boolean(svg));
  svg?.classList.toggle("lit", on);
  svg?.classList.toggle("unlit", !on);
}

/** Draws the plan of one page from the positions that the checker reports. */
function sheet(marked = null) {
  const { report, example, at } = shown;
  const plan = report.sketches[at];
  $("surface").replaceChildren();
  $("sheet-title").textContent = example ? "Example letter" : plan ? `Plan of page ${plan.page}` : "No page to draw";
  $("turn").hidden = report.sketches.length < 2;
  if (!plan) {
    add($("surface"), "p", "wait", "No page could be read");
    return;
  }
  $("where").textContent = `Page ${plan.page}, drawing ${at + 1} of ${report.sketches.length}`;
  $("before").disabled = at === 0;
  $("after").disabled = at === report.sketches.length - 1;

  const [x0, y0, x1, y1] = plan.view;
  const turned = Math.round(plan.rotate / 90) % 4;
  // PDF pages grow upwards, screens downwards.
  const place = (x, y) =>
    [[x - x0, y1 - y], [y - y0, x - x0], [x1 - x, y - y0], [y1 - y, x1 - x]][turned];
  const [w, h] = turned % 2 ? [y1 - y0, x1 - x0] : [x1 - x0, y1 - y0];
  const outline = (flat) => {
    const points = [];
    for (let i = 0; i < flat.length; i += 2) points.push(place(flat[i], flat[i + 1]));
    return points;
  };
  const path = (points) => points.map((p) => p.map((v) => v.toFixed(1)).join()).join(" ");

  const finds = [];
  for (const section of report.sections) {
    for (const group of section.groups) {
      for (const area of group.areas) {
        if (area.page === plan.page) finds.push({ section, group, area, points: outline(area.quad) });
      }
    }
  }
  // Room for text beside the page, but not for text that is miles away.
  const far = 0.35 * Math.max(w, h);
  const xs = finds.flatMap((f) => f.points.map((p) => p[0]));
  const ys = finds.flatMap((f) => f.points.map((p) => p[1]));
  const left = Math.max(Math.min(0, ...xs), -far);
  const top = Math.max(Math.min(0, ...ys), -far);
  const right = Math.min(Math.max(w, ...xs), w + far);
  const bottom = Math.min(Math.max(h, ...ys), h + far);
  const svg = draw($("surface"), "svg", {
    viewBox: `${left} ${top} ${right - left} ${bottom - top}`,
    role: "img",
    "aria-label": example
      ? "The invented letter with six black bars. The words that can still be copied are written on five of them; the list beside it has them all."
      : `Plan of page ${plan.page} with ${count(plan.bars.length, "dark or covering area", "dark or covering areas")} and ${count(finds.length, "position", "positions")} of findings. The list has their text.`,
  });
  draw(svg, "rect", { x: 0, y: 0, width: w, height: h, class: "paper" });

  const letters = (points, text, className) => {
    const [a, b, , d] = points;
    const along = [b[0] - a[0], b[1] - a[1]];
    const up = [d[0] - a[0], d[1] - a[1]];
    const width = Math.hypot(...along);
    const size = Math.hypot(...up);
    if (!text || width < 0.5 || size < 0.5) return;
    const angle = (Math.atan2(along[1], along[0]) * 180) / Math.PI;
    const base = [a[0] + 0.22 * up[0], a[1] + 0.22 * up[1]];
    draw(svg, "text", {
      transform: `translate(${base[0].toFixed(2)} ${base[1].toFixed(2)}) rotate(${angle.toFixed(2)})`,
      "font-size": size.toFixed(2),
      textLength: width.toFixed(2),
      lengthAdjust: "spacingAndGlyphs",
      class: className,
    }, text);
  };
  const extent = (points) => {
    const [px, py] = [points.map((p) => p[0]), points.map((p) => p[1])];
    return (Math.max(...px) - Math.min(...px)) * (Math.max(...py) - Math.min(...py));
  };

  for (const bar of plan.bars) {
    const points = outline(bar);
    draw(svg, "polygon", { points: path(points), class: extent(points) > (w * h) / 3 ? "bar wide" : "bar" });
  }
  for (const line of plan.lines) {
    const points = outline(line.quad);
    if (example) {
      letters(points, line.text, "word");
    } else {
      // A thinner stripe reads as a line of text.
      const [a, b, c, d] = points;
      const between = (p, q, t) => [p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])];
      const stripe = [between(a, d, 0.25), between(b, c, 0.25), between(b, c, 0.7), between(a, d, 0.7)];
      draw(svg, "polygon", { points: path(stripe), class: "line" });
    }
  }
  for (const { section, group, area, points } of finds) {
    const covered = section.kind === "covered_text" || section.kind === "repeated_label";
    const box = draw(svg, "polygon", { points: path(points), class: covered ? "box under" : "box" });
    box.group = group;
    // Text under a mark that was never applied is visible, and the example already shows it.
    if (example && section.kind === "unapplied_redaction") continue;
    if (section.kind === "hidden_annotation") continue;
    letters(points, area.text, covered ? "find" : "find dark");
  }
  $("caption").textContent = example
    ? "All names are invented. The bar after “Case officer” is empty: that one was redacted properly. The outlined sum was only marked for redaction."
    : "A plan, not a picture of your page: its outline, dark or covering areas, grey stripes for visible text, and the position of what was found.";
  if (example) {
    $("caption").append(" ");
    const link = add($("caption"), "a", "", "Download the letter");
    link.href = "example.pdf";
    link.download = "pdfleak-example.pdf";
    $("caption").append(" and try copying the bars in your own viewer.");
  }
  light(lit);
  if (marked) point(marked);
}

function example() {
  start(new Blob([bytes(ENGINE.example)]), "", true);
}

$("choose").onclick = () => $("file").click();
$("file").onchange = ({ target }) => {
  first(target.files);
  target.value = "";
};
$("cancel").onclick = () => {
  stop();
  clear($("source").textContent, "Cancelled", "The file was not checked.");
  add($("surface"), "p", "wait", "Not checked");
  say("Cancelled");
  $("choose").focus();
};
$("again").onclick = () => {
  example();
  $("choose").focus();
};
$("lit").onclick = () => light(true);
$("dark").onclick = () => light(false);
for (const [id, step] of [["before", -1], ["after", 1]]) {
  $(id).onclick = () => {
    shown.at += step;
    sheet();
    say($("sheet-title").textContent);
  };
}

const carriesFile = (event) => event.dataTransfer?.types.includes("Files");
let hide = 0;
addEventListener("dragover", (event) => {
  if (!carriesFile(event)) return;
  event.preventDefault();
  $("drop").hidden = false;
  clearTimeout(hide);
  // dragover repeats while a file is held over the page.
  hide = setTimeout(() => ($("drop").hidden = true), 400);
});
addEventListener("drop", (event) => {
  if (!carriesFile(event)) return;
  event.preventDefault();
  $("drop").hidden = true;
  if (engine) first(event.dataTransfer.files);
});

(async () => {
  try {
    engine = await WebAssembly.compile(bytes(ENGINE.wasm));
    // A worker from a blob inherits this page's policy, so it cannot open connections either.
    workerUrl = URL.createObjectURL(new Blob([ENGINE.worker], { type: "text/javascript" }));
    $("choose").disabled = false;
    example();
  } catch {
    clear("", "The checker cannot run in this browser", "It needs WebAssembly. Try a current version of Firefox, Chrome, Edge or Safari, or use the command-line program.");
    $("again").hidden = true;
  }
})();
