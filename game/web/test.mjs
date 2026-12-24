// Plays the recorded solution of every file in the built module, and one mistake: node web/test.mjs
// With a folder as an argument, it also saves the ten released PDFs there.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";

const source = readFileSync(new URL("../../docs/fit-to-release/engine.js", import.meta.url), "utf8");
const bytes = Buffer.from(source.match(/ENGINE = "([^"]+)"/)[1], "base64");
const folder = [/Users[\\/]+(?!nquill)\w+/, /AppData/i].find((p) => p.test(bytes.toString("latin1")));
assert.equal(folder, undefined, "the module names a local folder");
const env = {
  now: () => performance.now(),
  random: (at, n) => crypto.getRandomValues(new Uint8Array(wasm.memory.buffer, at >>> 0, n >>> 0)),
};
const wasm = (await WebAssembly.instantiate(bytes, { env })).instance.exports;
const call = (what, text) => {
  const data = new TextEncoder().encode(text);
  const at = wasm.game_alloc(data.length) >>> 0;
  new Uint8Array(wasm.memory.buffer, at, data.length).set(data);
  const out = wasm.game(what, at, data.length) >>> 0;
  const length = new DataView(wasm.memory.buffer).getUint32(out, true);
  return Buffer.from(new Uint8Array(wasm.memory.buffer, out + 4, length));
};
const { levels } = JSON.parse(call(0, ""));
// The words to hide, the treatment, and the options of the file parts.
const solutions = [
  [["Edda Stroud", "14 Cable Row"], 2, ""],
  [["Tobin Hale", "Mr Hale", "t.hale@pellow.example", "HALE-T"], 2, ""],
  [["0555 0119"], 2, "112"],
  [["Nessa Quill"], 2, "0101"],
  [["Lorna Beck"], 2, "212"],
  [["7702 1184 3096", "0555 0142"], 2, "1"],
  [["Wilmer Oakes"], 2, "11"],
  [["Oona Firth"], 2, "0211"],
  [["Bo Lim", "Henrietta Vanterpool", "B. L."], 3, ""],
  [["in 2009", "Olden", "to Olden"], 2, "01"],
];
assert.equal(levels.length, solutions.length);
solutions.forEach(([words, how, parts], n) => {
  const chunks = levels[n].lines.flatMap((l) => l.chunks);
  const state = (h) => `${n}:${chunks.map((c) => (words.includes(c) ? h : 0)).join("")}.${parts}`;
  assert.deepEqual(JSON.parse(call(1, state(how))).problems, [], `file ${n + 1}`);
  const covered = JSON.parse(call(1, state(1))).problems;
  assert.ok(covered.some((p) => p.engine && p.kind === "covered_text"), `file ${n + 1}, only covered`);
  const pdf = call(2, state(how));
  assert.equal(pdf.subarray(0, 5).toString(), "%PDF-");
  if (process.argv[2]) writeFileSync(`${process.argv[2]}/released-${n + 1}.pdf`, pdf);
});
assert.ok(JSON.parse(call(1, "0:9.")).error);
console.log(`${levels.length} files: solutions pass, bars alone fail`);
