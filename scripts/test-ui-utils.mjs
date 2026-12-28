import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import ts from 'typescript';

// The utilities also run in Node for these tests. The UI supplies navigator.
if (!('navigator' in globalThis)) {
  Object.defineProperty(globalThis, 'navigator', { value: { userAgent: 'test' } });
}

const source = await readFile(new URL('../src/lib/util.ts', import.meta.url), 'utf8');
const { outputText } = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
});
const {
  csvCell,
  sameValues,
  uniqueAttributes,
  resultColumns,
  splitDn,
  inferConnEnv,
  formatRelativeTime,
} = await import('data:text/javascript;base64,' + Buffer.from(outputText).toString('base64'));

test('unordered values account for duplicates', () => {
  assert.equal(sameValues(['a', 'b'], ['b', 'a']), true);
  assert.equal(sameValues(['a', 'a'], ['a', 'b']), false);
  assert.equal(sameValues(['a', 'a'], ['a', 'a']), true);
  assert.equal(sameValues([], ['a']), false);
});

test('search columns are deduplicated without changing their order', () => {
  assert.deepEqual(uniqueAttributes(['cn', 'CN', 'mail', 'cn']), ['cn', 'mail']);
  assert.deepEqual(resultColumns([], ['cn', 'cn', 'mail']), ['cn', 'mail']);
});

test('DN splitting preserves escaped commas', () => {
  assert.deepEqual(splitDn('cn=Doe\\, Jane,ou=People,dc=example'), [
    'cn=Doe\\, Jane',
    'ou=People',
    'dc=example',
  ]);
  assert.deepEqual(splitDn(''), []);
});

test('csvCell neutralizes formula-injection prefixes and quotes RFC 4180 delimiters', () => {
  assert.equal(csvCell('=1+1'), "'=1+1");
  assert.equal(csvCell('+1'), "'+1");
  assert.equal(csvCell('-1'), "'-1");
  assert.equal(csvCell('@SUM(A1)'), "'@SUM(A1)");
  assert.equal(csvCell('|cmd'), "'|cmd");
  assert.equal(csvCell('\t=1'), "'\t=1");
  assert.equal(csvCell('\r=1'), `"'${'\r'}=1"`);
  assert.equal(csvCell('  =1+1'), "'  =1+1");
  assert.equal(csvCell('\n=1+1'), `"'${'\n'}=1+1"`);
  assert.equal(csvCell('plain'), 'plain');
  assert.equal(csvCell('a, "b"'), '"a, ""b"""');
});

test('inferConnEnv classifies LOCAL, PROD, and LAB profiles', () => {
  assert.equal(inferConnEnv({ name: 'Directory', host: 'localhost' }), 'LOCAL');
  assert.equal(inferConnEnv({ name: 'Directory', host: '127.0.0.1' }), 'LOCAL');
  assert.equal(inferConnEnv({ name: 'Directory', host: '::1' }), 'LOCAL');
  assert.equal(inferConnEnv({ name: 'Directory', host: '[::1]' }), 'LOCAL');
  assert.equal(inferConnEnv({ name: 'Local Dev', host: 'ldap.example.com' }), 'LOCAL');
  assert.equal(inferConnEnv({ name: 'Prod Active Directory', host: 'ad.example.com' }), 'PROD');
  assert.equal(inferConnEnv({ name: 'PRD LDAP', host: 'ldap.example.com' }), 'PROD');
  assert.equal(inferConnEnv({ name: 'MegaCorp', host: 'ldap.megacorp.test' }), 'LAB');
});

test('formatRelativeTime formats empty and elapsed timestamps', () => {
  const now = 1_700_000_000_000;
  assert.equal(formatRelativeTime(undefined, now), null);
  assert.equal(formatRelativeTime(0, now), null);
  assert.equal(formatRelativeTime(now - 30_000, now), 'Just now');
  assert.equal(formatRelativeTime(now - 2 * 60_000, now), '2m ago');
  assert.equal(formatRelativeTime(now - 3 * 3_600_000, now), '3h ago');
  assert.equal(formatRelativeTime(now - 86_400_000, now), 'Yesterday');
  assert.equal(formatRelativeTime(now - 4 * 86_400_000, now), '4d ago');
  assert.equal(formatRelativeTime(now - 2 * 604_800_000, now), '2w ago');
});
