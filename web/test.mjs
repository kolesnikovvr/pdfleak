// Compares the module that the page ships with the command-line program, file by file:
//   cargo build --release && cargo run --example gen_corpus -- corpus
//   node web/test.mjs target/release/pdfleak corpus [more folders with PDFs]
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const [cli, ...folders] = process.argv.slice(2);
if (!cli || !folders.length) throw new Error("usage: node web/test.mjs <pdfleak> <folder>...");
const docs = join(dirname(dirname(fileURLToPath(import.meta.url))), "docs");
const engine = new Function(`${readFileSync(join(docs, "engine.js"), "utf8")}; return ENGINE;`)();
const wasm = Buffer.from(engine.wasm, "base64");
const problems = [];
const expect = (ok, text) => ok || problems.push(text);

expect(wasm.equals(readFileSync(join(docs, "pdfleak.wasm"))), "engine.js is not pdfleak.wasm");
expect(
  Buffer.from(engine.example, "base64").equals(readFileSync(join(docs, "example.pdf"))),
  "engine.js does not hold example.pdf",
);
const module = new WebAssembly.Module(wasm);
const imports = WebAssembly.Module.imports(module).map((i) => `${i.module}.${i.name}`);
expect(
  imports.sort().join() === "env.now,env.random",
  `the module may only ask for the time and random bytes, not ${imports}`,
);
const check = new Function("self", `${engine.worker}; return check;`)({});

const program = (path, ...options) => {
  const run = spawnSync(cli, [...options, path], { encoding: "utf8", maxBuffer: 1 << 30 });
  return { text: run.stdout, code: run.status };
};
const tally = { files: 0, same: 0, trapped: 0, findings: 0, cliMs: 0, wasmMs: 0 };

/** Both programs on one file. Returns the exit code of the command line. */
function compare(path, label = basename(path)) {
  const bytes = readFileSync(path);
  tally.files += 1;
  let start = performance.now();
  const native = program(path, "--json");
  tally.cliMs += performance.now() - start;
  let json;
  start = performance.now();
  try {
    json = check(module, bytes, path, 2);
  } catch (error) {
    // The page then says "could not check this file", which is allowed but worth knowing.
    tally.trapped += 1;
    console.log(`${label}: the module stopped (${error.message}); exit code of the CLI ${native.code}`);
    return native.code;
  }
  tally.wasmMs += performance.now() - start;
  const findings = JSON.parse(native.text).findings;
  const view = JSON.parse(check(module, bytes, "", 0));
  const same =
    json === native.text &&
    check(module, bytes, path, 3) === program(path).text &&
    view.found === findings.length &&
    view.not_checked.length === JSON.parse(native.text).not_checked.length;
  expect(same, `${label}: the results differ`);
  tally.same += same;
  tally.findings += findings.length;
  return native.code;
}

const report = (title) => {
  console.log(
    `${title}: ${tally.same} of ${tally.files} identical, ${tally.trapped} stopped, ` +
      `${tally.findings} findings; CLI ${Math.round(tally.cliMs)} ms with start, ` +
      `module ${Math.round(tally.wasmMs)} ms`,
  );
  for (const key in tally) tally[key] = 0;
};

const pdfs = folders.map((folder) =>
  readdirSync(folder).filter((n) => /\.pdf$/i.test(n)).sort().map((n) => join(folder, n)),
);
for (const [i, files] of pdfs.entries()) {
  files.forEach((path) => compare(path));
  report(folders[i]);
}
// Encrypted files must get the answer of the command line, not a crash.
const locked = join(folders[0], "encrypted");
if (existsSync(locked)) {
  for (const name of readdirSync(locked).sort()) {
    const path = join(locked, name);
    expect(compare(path) === 2, `${name} looks checked`);
    expect(/"the file is encrypted/.test(program(path, "--json").text), `${name}: another reason`);
  }
  expect(tally.trapped === 0, "the module stopped at an encrypted file");
  report("encrypted");
}
compare(join(docs, "example.pdf"));
report("example");

// Damaged input: the same answer as the command line, and never "complete" for these.
const temporary = mkdtempSync(join(tmpdir(), "pdfleak-"));
const path = join(temporary, "damaged.pdf");
const damaged = (bytes, label) => {
  writeFileSync(path, bytes);
  return compare(path, label);
};
let seed = 7;
const random = (n) => (seed = (seed * 48271) % 2147483647) % n;
expect(damaged(Buffer.alloc(0), "empty") === 2, "an empty file looks clean");
expect(damaged(Buffer.from("hello"), "hello") === 2, "a text file looks clean");
const noise = Buffer.from(Array.from({ length: 50_000 }, () => random(256)));
expect(damaged(noise, "noise") === 2, "noise looks clean");
expect(damaged(Buffer.concat([Buffer.from("%PDF-1.7\n"), noise]), "PDF noise") === 2, "PDF noise looks clean");
for (const source of pdfs[0]) {
  const whole = readFileSync(source);
  for (const share of [0.3, 0.6, 0.9]) {
    const code = damaged(whole.subarray(0, whole.length * share), `${basename(source)} cut at ${share}`);
    expect(code !== 0, `${basename(source)} cut at ${share} looks clean`);
  }
  // Only the last end marker is missing. In d10, an older version is complete without it.
  const code = damaged(whole.subarray(0, whole.length - 7), `${basename(source)} without its end`);
  expect(code !== 0, `${basename(source)} without its end looks clean`);
  for (let round = 0; round < 3; round += 1) {
    const bytes = Buffer.from(whole);
    for (let i = 0; i < 4; i += 1) bytes[random(bytes.length)] = random(256);
    damaged(bytes, `${basename(source)} changed, round ${round}`);
  }
}
rmSync(temporary, { recursive: true });
report("damaged");

console.log(problems.length ? `FAILED\n${problems.join("\n")}` : "all checks passed");
process.exitCode = problems.length ? 1 : 0;
