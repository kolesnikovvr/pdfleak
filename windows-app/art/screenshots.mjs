// Takes the store screenshots from the running program. Start it first with
//   WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 and a spare LOCALAPPDATA,
// and a folder of invented PDFs, "Papers to publish", as its argument. Then: node art/screenshots.mjs
// The pictures show C:\ in place of the folders above it, which can contain a user name.
import { attach } from "./cdp.mjs";
import fs from "fs";
import path from "path";
const out = path.join(import.meta.dirname, "..", "out", "listing-images");
fs.mkdirSync(out, { recursive: true });
const c = await attach();
const theme = (value) => c.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value }] });
async function snap(name) {
  await c.js("document.activeElement?.blur()");
  await c.sleep(900);
  const { data } = await c.send("Page.captureScreenshot", { format: "png" });
  fs.writeFileSync(path.join(out, name), Buffer.from(data, "base64"));
}
const pick = (name) => c.js(`[...document.querySelectorAll(".row")].find((r) => r.textContent.includes(${JSON.stringify(name)})).click()`);
await c.sleep(2500);
await c.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 800, deviceScaleFactor: 1.5, mobile: false });
await c.js(`for (const f of files.values()) f.path = f.path.replace(/^.*(?=Papers to publish)/, "C:\\\\")`);
await theme("light");
await pick("Decision");
await snap("2-a-folder-checked.png");
await pick("Insurance");
await snap("3-not-checked-is-said.png");
await pick("Notice of meeting");
await snap("4-nothing-found.png");
await c.js("$('clear').click()");
await c.sleep(300);
await snap("6-start.png");
await c.js("$('example').click()");
await c.sleep(1200);
await snap("1-what-is-under-the-bars.png");
await theme("dark");
await snap("5-dark.png");
await theme("light");
await c.js("$('about-open').click()");
await snap("7-limits.png");
process.exit(0);
