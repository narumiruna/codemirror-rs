// Replay bounded JSON fold and bracket queries against published state trees.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-json-viewport-services.'));
try {
  const {load} = pinnedModules(process.argv[2], scratch);
  const {EditorState, Text} = await load('@codemirror/state');
  const {ensureSyntaxTree, foldable, matchBrackets, syntaxTree} = await load('@codemirror/language');
  const {json} = await load('@codemirror/lang-json');
  const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
  Date.now = () => 4_000_000;
  const rows = [
    ['same-line openers', '{"x":[\r\n  1,\r\n  {"nest":[\r\n   2\r\n  ]}\r\n]}', null, '{}[]', true],
    ['unfinished real EOF', '[\n {"x":[\n 0,\n 1\n', null, '()', false],
    ['explicit CR content and Unicode', ' {\r  "💡": [\r\n "( x )", 1\r\n ]\r\n}', '||', '()', true],
    ['partial then complete', '[\n  {"x":[\n    1\n  ]},\n  {"long":[\n' + '    1,\n'.repeat(600) + '    9\n  ]}\n]', null, '[]{}', true],
  ];
  for (const [name, raw, separator, brackets, afterCursor] of rows) {
    const doc = separator === null ? raw : Text.of(raw.split(/\r?\n/));
    let state = EditorState.create({doc, extensions: [json(), closeBrackets(), separator === null ? [] : EditorState.lineSeparator.of(separator)]});
    const {byteAt} = projectedOffsets(raw);
    const maxScanDistance = 2;
    const config = {maxScanDistance, brackets, afterCursor};
    const range = match => match ? [byteAt(match.from), byteAt(match.to)] : null;
    const captures = [];
    function capture(complete) {
      const folds = [];
      const probes = [];
      for (let line = 1; line <= Math.min(8, state.doc.lines); line++) {
        const {from, to} = state.doc.line(line);
        folds.push([byteAt(from), byteAt(to), range(foldable(state, from, to))]);
      }
      for (const {index} of state.doc.toString().matchAll(/[\[\]{}()]/g)) {
        if (index > 200) break;
        for (const head of [index, index + 1]) {
          const hit = matchBrackets(state, head, -1, config)
            || (head > 0 && matchBrackets(state, head - 1, 1, config))
            || (afterCursor && (matchBrackets(state, head, 1, config)
              || (head < state.doc.length && matchBrackets(state, head + 1, -1, config))));
          probes.push([byteAt(head), hit ? [range(hit.start), range(hit.end), hit.matched] : null]);
        }
      }
      const quotes = [];
      const text = state.doc.toString();
      for (const {index, 0: char} of text.matchAll(/["(]/g)) {
        if (index > 200) break;
        const head = index + (char === '(' ? 1 : 0);
        const tr = insertBracket(state.update({selection: {anchor: head}}).state, '"');
        let decision = null;
        if (tr) {
          const changes = [];
          tr.changes.iterChanges((from, to, _fromB, _toB, insert) => {
            changes.push([byteAt(from), byteAt(to), insert.toString()]);
          });
          decision = [changes, tr.newSelection.main.head - head];
        }
        quotes.push([byteAt(head), decision]);
      }
      captures.push({complete, rootEnd: byteAt(syntaxTree(state).length), folds, probes, quotes});
    }
    capture(syntaxTree(state).length === state.doc.length);
    if (!captures[0].complete) {
      ensureSyntaxTree(state, state.doc.length, 100);
      state = state.update({}).state;
      capture(true);
    }
    console.log(JSON.stringify({name, raw, separator, config, captures}));
  }
} finally {
  rmSync(scratch, {recursive: true, force: true});
}
