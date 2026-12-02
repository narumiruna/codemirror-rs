// node crates/parity-tests/tests/fixtures/search_utf16_literal_query.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-literal-query.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {EditorState, Text} = await load('@codemirror/state');
  const {SearchQuery} = await load('@codemirror/search');
  const units = str => Array.from({length: str.length}, (_, at) => str.charCodeAt(at));
  for (const spec of [
    {doc: ['banana anana'], query: 'ana', reject: [1, 7]},
    {doc: ['ﬃ ﬀ A fF'], query: 'f', reject: [0, 2], ignoreCase: true},
    {doc: ['é école xe\u0301 e\u0301!'], query: 'é', wholeWord: true, ignoreCase: true},
    {doc: ['😀a / a😀 a x'], query: 'a', wholeWord: true, extra: '\ud83d', caret: 1, reject: [10]},
    {doc: ['😀a / a😀 a x'], query: 'a', wholeWord: true, extra: '\ud83d', caret: 0},
    {doc: ['x😀x 😀 \ude00'], query: '\ude00', from: 2, to: 9, wholeWord: true, extra: '\ude00', caret: 1},
    {doc: ['x\r\na a\r', 'a b'], query: 'a\r\na', wholeWord: true, reject: []},
    {doc: ['𐐀A 𐐀A A!'], query: 'A', from: 2, to: 10, wholeWord: true, reject: []},
    {doc: ['a\u200d𐐀\u200d😃a a'], query: 'a', wholeWord: true, from: 0, to: 10},
    {doc: ['abc'], query: '', wholeWord: true, reject: []},
  ]) {
    const doc = Text.of(spec.doc);
    const {from = 0, to = doc.length, caret = 0, wholeWord = false, ignoreCase = false} = spec;
    const seen = [];
    const state = EditorState.create({doc, selection: {anchor: caret}, extensions:
      spec.extra ? EditorState.languageData.of((_, at) => at === 1 ? [{wordChars: spec.extra}] : []) : []});
    const query = new SearchQuery({search: spec.query, caseSensitive: !ignoreCase, literal: true, wholeWord,
      test: spec.reject && ((str, original, start, end) => {
        seen.push([units(str), start, end, original.selection.main.head]);
        return !spec.reject.includes(start);
      }),
    });
    const result = [];
    const cursor = query.getCursor(state, from, to);
    while (!cursor.next().done) {
      const {from, to, precise} = cursor.value;
      result.push([from, to, precise]);
    }
    console.log(JSON.stringify({...spec, doc: JSON.stringify(doc.toJSON()), query: units(spec.query),
      extra: units(spec.extra ?? ''), from, to, caret, wholeWord, ignoreCase, result, seen}));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
