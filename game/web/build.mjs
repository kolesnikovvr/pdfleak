// Builds the game's module and the list of libraries in it: node web/build.mjs
// Needs Rust with the target wasm32-unknown-unknown, and Node 22 or newer. No other tools.
import { execFileSync } from "node:child_process";
import { cpSync, copyFileSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const game = dirname(dirname(fileURLToPath(import.meta.url)));
const root = dirname(game);
const docs = join(root, "docs", "fit-to-release");
const target = resolve(game, process.env.CARGO_TARGET_DIR ?? "target");
const cargoHome = process.env.CARGO_HOME ?? join(homedir(), ".cargo");

// Cargo mixes the full path of a dependency outside the workspace into the names inside the module,
// so each folder would give a different file. A copy with both packages in one workspace does not.
const stage = join(target, "stage");
rmSync(stage, { recursive: true, force: true });
for (const [from, to] of [[root, "pdfleak"], [game, "pdfleak/game"]]) {
  mkdirSync(join(stage, to), { recursive: true });
  cpSync(join(from, "src"), join(stage, to, "src"), { recursive: true });
}
// Only the profile of the workspace counts.
const split = (folder) => readFileSync(join(folder, "Cargo.toml"), "utf8").replaceAll("\r\n", "\n").split(/(?=^(?:#.*\n)*\[profile\.)/m);
writeFileSync(join(stage, "pdfleak", "Cargo.toml"), split(root)[0]);
const [manifest, profile] = split(game);
writeFileSync(join(stage, "pdfleak", "game", "Cargo.toml"), manifest);
writeFileSync(join(stage, "Cargo.toml"), `[workspace]\nresolver = "3"\nmembers = ["pdfleak", "pdfleak/game"]\n\n${profile}`);
copyFileSync(join(game, "Cargo.lock"), join(stage, "Cargo.lock"));

const flags = [
  // Keep folder names of this computer out of the file.
  `--remap-path-prefix=${cargoHome}=/cargo`,
  `--remap-path-prefix=${stage}=/source`,
  // pdfleak takes random numbers from the page.
  '--cfg=getrandom_backend="custom"',
  "-Clink-arg=-zstack-size=8388608",
];
const run = (command, args, options = {}) =>
  execFileSync(command, args, { cwd: stage, encoding: "utf8", maxBuffer: 1 << 28, ...options });
run("cargo",
  ["rustc", "--locked", "-p", "fit-to-release", "--lib", "--crate-type", "cdylib", "--profile", "web",
    "--target", "wasm32-unknown-unknown"],
  { stdio: "inherit", env: { ...process.env, CARGO_TARGET_DIR: target, CARGO_ENCODED_RUSTFLAGS: flags.join("\x1f") } });
const wasm = readFileSync(join(target, "wasm32-unknown-unknown", "web", "fit_to_release.wasm"));

// The page may not open connections, so the module arrives inside a script.
writeFileSync(join(docs, "engine.js"),
  `// Written by game/web/build.mjs from the Rust sources. Do not edit.\n"use strict";\nconst ENGINE = "${wasm.toString("base64")}";\n`);

// The licences of everything that is compiled in.
const platform = "wasm32-unknown-unknown";
const { packages } = JSON.parse(run("cargo", ["metadata", "--format-version", "1", "--locked", "--filter-platform", platform]));
const tree = run("cargo", ["tree", "--locked", "-p", "fit-to-release", "--edges", "normal", "--prefix", "none", "--format", "{p}", "--target", platform]);
const used = new Set(tree.split("\n").filter(Boolean).map((line) => line.split(" ").slice(0, 2).join(" ")));
const rust = join(run("rustc", ["--print", "sysroot"]).trim(), "share", "doc", "rust");
const clean = (text) => text.replaceAll("\r\n", "\n").trim();
const texts = (p) => {
  const folder = dirname(p.manifest_path);
  return readdirSync(folder).sort().filter((f) => /^(licen[sc]e|copying|copyright|notice|unlicense)/i.test(f))
    .map((f) => join(folder, f)).filter((f) => statSync(f).isFile()).map((f) => clean(readFileSync(f, "utf8")));
};
const groups = new Map();
for (const p of packages) {
  if (!p.source || !used.has(`${p.name} v${p.version}`)) continue;
  let own = texts(p);
  // Published from one repository, but only the second package has the text.
  if (!own.length && p.name === "alloc-stdlib") own = texts(packages.find((other) => other.name === "alloc-no-stdlib"));
  if (!own.length) {
    // Some packages name the MIT licence without its text. The standard text comes with Rust.
    if (!/\bMIT\b/.test(p.license ?? "")) throw new Error(`${p.name} has no text of its licence ${p.license}`);
    own = [`The package has no copy of the MIT licence. Authors: ${p.authors.join(", ") || `see ${p.repository}`}\n\n${clean(readFileSync(join(rust, "licenses", "MIT.txt"), "utf8"))}`];
  }
  const text = own.join("\n\n");
  groups.set(text, [...(groups.get(text) ?? []), `${p.name} ${p.version} (${p.license})`]);
}
const count = [...groups.values()].flat().length;
if (count !== used.size - 2) throw new Error(`${used.size - 2} libraries, but ${count} licences`);
const parts = [
  "Fit to Release and pdfleak are licensed under AGPL-3.0-only:\nhttps://github.com/kolesnikovvr/pdfleak/blob/main/LICENSE\n\nThe game's module also contains the following components.",
  "The Rust standard library\n\nCopyright (c) The Rust Project Developers and others. Its licences and those of its parts are\nin rust-library-licenses.html, next to this file.",
  ...[...groups].map(([text, names]) => `${names.join("\n")}\n\n${text}`),
];
writeFileSync(join(docs, "licenses.txt"), parts.join(`\n\n${"=".repeat(72)}\n\n`) + "\n");
writeFileSync(join(docs, "rust-library-licenses.html"), readFileSync(join(rust, "COPYRIGHT-library.html"), "utf8").replaceAll("\r\n", "\n"));
console.log(`module ${wasm.length} bytes, ${count} libraries`);
