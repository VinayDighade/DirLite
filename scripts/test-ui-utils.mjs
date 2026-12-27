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
const { sameValues, uniqueAttributes, resultColumns, splitDn } = await import(
  'data:text/javascript;base64,' + Buffer.from(outputText).toString('base64')
);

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
