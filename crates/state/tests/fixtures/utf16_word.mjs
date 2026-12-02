// node crates/state/tests/fixtures/utf16_word.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-word.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {EditorState, Text} = await load('@codemirror/state');
  const pairs = [
    ['', '𐐀', '𐐀'[0], '𐐀'[1], '😀', '😃', '😀'[0], '😀'[1], '\ud800', '\u0301', '\u05b0', '\u00b2',
      ' ', '\r\n\ufeff', '\u0085', '\u2028', 'a\u0301', '_', '-', '\u200d', '😀\u200d😃'],
    ['.', '-', ' ', '1', '東', 'A', '\udc00', '/'],
  ];
  const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
  for (const [lines, probes, providers] of [
    [['𐐀a\ud800..𐐀', 'a\u0301a\r\n東\u200d😀\ufeffz'], pairs[0], []],
    [['a😀-😃b .\ud83d z', '\ude00.\u0085\u00b2/ a'], pairs[0], [[1, 5, '\ud83d- '], [6, 9, ''], [0, 21, '\ude00.']]],
    [['ab.cd', '-𐐀', '', '中/a'], pairs[1], [[3, 5, '.'], [7, 9, '\udc00'], [0, 20, '-']]],
  ]) {
    const doc = Text.of(lines);
    const state = EditorState.create({doc, extensions: providers.map(([from, to, wordChars]) =>
      EditorState.languageData.of((_, pos) => pos >= from && pos < to ? [{wordChars}] : []))});
    const queries = [];
    for (let pos = 0; pos <= doc.length; pos++) {
      const category = state.charCategorizer(pos);
      const word = state.wordAt(pos);
      queries.push([word ? [word.from, word.to] : null, probes.map(category)]);
    }
    console.log(JSON.stringify({doc: JSON.stringify(lines), probes: probes.map(units),
      providers: providers.map(([from, to, value]) => [from, to, units(value)]), queries}));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
