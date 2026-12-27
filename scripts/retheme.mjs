// Replaces fixed Tailwind palette classes with theme tokens in every .svelte file.
// Usage: node scripts/retheme.mjs          (preview only)
//        node scripts/retheme.mjs --write  (apply; commit first)
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const write = process.argv.includes('--write');

// Exact strings that need a hand-picked result. Applied first.
const SPECIAL = [
  [
    'bg-zinc-900 px-3 py-2 text-white shadow-lg dark:bg-zinc-100 dark:text-zinc-900',
    'border border-line bg-elevated px-3 py-2 text-fg shadow-pop',
  ],
  ['bg-white shadow-2xl', 'bg-surface shadow-pop'],
];

const PALETTE =
  /^((?:[\w-]+:)*)(bg|text|border(?:-[trblxy])?|ring)-(zinc|red|emerald|amber|sky|violet|white)(?:-(\d+))?(\/\d+)?$/;
const TONE = { red: 'danger', emerald: 'ok', amber: 'warn', sky: 'accent', violet: 'ico-group' };

function token(prop, color, shade, alpha) {
  const n = Number(shade);
  if (color === 'white') return prop === 'bg' ? `bg-surface${alpha}` : null; // text-white stays
  if (color === 'zinc') {
    if (prop === 'bg') return `bg-${n <= 50 ? 'chrome' : 'elevated'}${alpha}`;
    if (prop === 'text') return `text-${n <= 400 ? 'subtle' : n <= 600 ? 'muted' : 'fg'}${alpha}`;
    return `${prop}-line${alpha}`;
  }
  const tone = TONE[color];
  if (prop === 'bg') return n <= 200 ? `bg-${tone}/10` : `bg-${tone}${alpha}`;
  if (prop === 'text') return `text-${tone}${alpha}`;
  return `${prop}-${tone}/40`;
}

function convert(source) {
  let out = source;
  for (const [from, to] of SPECIAL) out = out.split(from).join(to);
  // A class token starts after a space, quote, backtick or brace.
  return out.replace(
    /( ?)((?<![^\s"'`{}])(?:[\w-]+:)*(?:bg|text|border|ring)[\w/-]*)/g,
    (match, space, cls) => {
      const m = cls.match(PALETTE);
      if (!m) return match;
      const [, prefix, prop, color, shade, alpha = ''] = m;
      if (prefix.includes('dark:')) return ''; // the token already covers both themes
      const next = token(prop, color, shade, alpha);
      return next ? space + prefix + next : match;
    },
  );
}

function svelteFiles(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory()
      ? svelteFiles(join(dir, e.name))
      : e.name.endsWith('.svelte')
        ? [join(dir, e.name)]
        : [],
  );
}

let changed = 0;
for (const file of svelteFiles('src')) {
  const before = readFileSync(file, 'utf8');
  const after = convert(before);
  const left = after.match(
    /(?:[\w-]+:)*(?:bg|text|border|ring)(?:-[trblxy])?-(?:zinc|red|emerald|amber|sky|violet)-\d+/g,
  );
  if (left) console.log(`CHECK ${file}: ${left.join(' ')}`);
  if (after === before) continue;
  changed++;
  console.log(`${write ? 'updated' : 'would update'} ${file}`);
  if (write) writeFileSync(file, after);
}
console.log(`${changed} file(s) ${write ? 'updated' : 'to update'}`);
