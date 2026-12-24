// Runs in a worker without network access. One worker checks one file and is then thrown away,
// so a crash or an endless loop cannot reach the page.
"use strict";

function check(module, bytes, name, mode) {
  const env = {
    now: () => performance.now(),
    random: (at, length) =>
      crypto.getRandomValues(new Uint8Array(wasm.memory.buffer, at >>> 0, length >>> 0)),
  };
  const wasm = new WebAssembly.Instance(module, { env }).exports;
  const put = (data) => {
    const at = wasm.alloc(data.length) >>> 0;
    new Uint8Array(wasm.memory.buffer, at, data.length).set(data);
    return at;
  };
  const label = new TextEncoder().encode(name);
  const file = put(bytes);
  const title = put(label);
  const out = wasm.run(file, bytes.length, title, label.length, mode) >>> 0;
  const length = new DataView(wasm.memory.buffer).getUint32(out, true);
  return new TextDecoder("utf-8", { fatal: true }).decode(
    new Uint8Array(wasm.memory.buffer, out + 4, length),
  );
}

self.onmessage = async ({ data }) => {
  let bytes;
  try {
    bytes = new Uint8Array(await data.file.arrayBuffer());
  } catch {
    self.postMessage({ failed: "The browser could not read it." });
    return;
  }
  try {
    self.postMessage({ report: JSON.parse(check(data.module, bytes, "", data.mode)) });
  } catch {
    // A trap, a full stack or too little memory. Whatever it was, there is no result.
    self.postMessage({ failed: "The file made the checker fail." });
  }
};
