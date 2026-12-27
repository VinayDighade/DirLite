// Checks built frontend asset sizes against DirLite's lightweight budgets.
// Run after `npm run build`: node scripts/check-bundle-size.mjs
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { gzipSync } from 'node:zlib';

const ASSETS_DIR = join('dist', 'assets');
// Budgets cover bundled Svelte + TanStack Virtual + Lucide + self-hosted variable fonts.
const MAX_JS_RAW_KB = 250;
const MAX_JS_GZIP_KB = 90;
const MAX_CSS_RAW_KB = 80;
const MAX_FONT_RAW_KB = 600;

function kb(bytes) {
  return bytes / 1024;
}

const files = readdirSync(ASSETS_DIR);
let jsRaw = 0;
let jsGzip = 0;
let cssRaw = 0;
let fontRaw = 0;

for (const file of files) {
  const full = join(ASSETS_DIR, file);
  const size = statSync(full).size;
  if (file.endsWith('.js')) {
    jsRaw += size;
    jsGzip += gzipSync(readFileSync(full)).length;
  } else if (file.endsWith('.css')) {
    cssRaw += size;
  } else if (file.endsWith('.woff2') || file.endsWith('.woff')) {
    fontRaw += size;
  }
}

const report = [
  ['JS (raw)', kb(jsRaw), MAX_JS_RAW_KB],
  ['JS (gzip)', kb(jsGzip), MAX_JS_GZIP_KB],
  ['CSS (raw)', kb(cssRaw), MAX_CSS_RAW_KB],
  ['Fonts (raw)', kb(fontRaw), MAX_FONT_RAW_KB],
];

let failed = false;
for (const [label, actual, limit] of report) {
  const ok = actual <= limit;
  if (!ok) failed = true;
  console.log(
    `${ok ? 'OK  ' : 'FAIL'} ${label.padEnd(12)} ${actual.toFixed(1).padStart(6)} kB / ${limit} kB`,
  );
}

if (failed) {
  process.exit(1);
}
