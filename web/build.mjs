// Builds the web page's module and example: node web/build.mjs
// Needs Rust with the target wasm32-unknown-unknown, and Node 22 or newer. No other tools.
import { execFileSync } from "node:child_process";
import { copyFileSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const target = resolve(root, process.env.CARGO_TARGET_DIR ?? "target");
const cargoHome = process.env.CARGO_HOME ?? join(homedir(), ".cargo");
const docs = (name) => join(root, "docs", name);
const cargo = (args, env = {}) =>
  execFileSync("cargo", args, { cwd: root, stdio: "inherit", env: { ...process.env, ...env } });

const flags = [
  // Keep folder names of this computer out of the file.
  `--remap-path-prefix=${cargoHome}=/cargo`,
  `--remap-path-prefix=${root}=/pdfleak`,
  // Random numbers come from the page; see src/web.rs.
  '--cfg=getrandom_backend="custom"',
  "-Clink-arg=-zstack-size=16777216",
  "-Clink-arg=--max-memory=2147483648",
];
cargo(
  ["rustc", "--locked", "--lib", "--crate-type", "cdylib", "--profile", "web",
    "--target", "wasm32-unknown-unknown"],
  { CARGO_ENCODED_RUSTFLAGS: flags.join("\x1f") },
);
copyFileSync(join(target, "wasm32-unknown-unknown", "web", "pdfleak.wasm"), docs("pdfleak.wasm"));
cargo(["run", "--quiet", "--locked", "--example", "gen_example", "--", docs("example.pdf")]);

// The page may not open connections, so everything it needs arrives as a script.
const base64 = (name) => readFileSync(docs(name)).toString("base64");
const worker = readFileSync(join(root, "web", "worker.js"), "utf8").replaceAll("\r\n", "\n");
writeFileSync(
  docs("engine.js"),
  `// Written by web/build.mjs from pdfleak.wasm, example.pdf and web/worker.js. Do not edit.
"use strict";
const ENGINE = {
  worker: ${JSON.stringify(worker)},
  example: "${base64("example.pdf")}",
  wasm: "${base64("pdfleak.wasm")}",
};
`,
);
for (const name of ["pdfleak.wasm", "engine.js", "example.pdf"]) {
  console.log(`docs/${name}: ${statSync(docs(name)).size} bytes`);
}
