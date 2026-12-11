// Fail if the JavaScript a first visit downloads exceeds the budget in
// section 8 of the frontend doc: 200 KB gzipped. Run after `vp build`.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const budget = 200 * 1024;
const dist = fileURLToPath(new URL("../dist/", import.meta.url));
const html = readFileSync(join(dist, "index.html"), "utf8");
const initial = [
  ...html.matchAll(/<script[^>]+type="module"[^>]+src="\/([^"]+)"/g),
  ...html.matchAll(/<link[^>]+rel="modulepreload"[^>]+href="\/([^"]+)"/g),
].map((match) => match[1] ?? "");

if (initial.length === 0) {
  console.error("No entry scripts found in dist/index.html; build first.");
  process.exit(2);
}
let total = 0;
for (const file of new Set(initial)) {
  const size = gzipSync(readFileSync(join(dist, file))).length;
  total += size;
  console.log(`${(size / 1024).toFixed(1).padStart(7)} KB  ${file}`);
}
console.log(
  `${(total / 1024).toFixed(1).padStart(7)} KB  initial JavaScript, gzipped (budget ${budget / 1024} KB)`,
);
process.exitCode = total <= budget ? 0 : 1;
