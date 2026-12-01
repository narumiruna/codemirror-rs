import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const cases = [
  ['literal CR before a nested opener', '  {\r      "x": [\n0\n]}', '||'],
  ['default CR before a nested opener', '  {\r      "x": [\n0\n]}', null],
  ['literal CR after opening bracket', '[\r    0,\n 1\n]', '\n'],
  ['CR as content before a CRLF', ' [\r\r\n 0,\r\n 1\r\n]', '||'],
  ['Unicode and CR in a property line', ' {\r    "💡": [\r\n 0\r\n ]\r\n}', '\r\n'],
  ['literal CR in malformed string', '{"s":"x\ry",\n"value": [\n 0\n]}', '||'],
  ['default CR in malformed string', '{"s":"x\ry",\n"value": [\n 0\n]}', null],
  ['literal CR before final closer', ' {\n   "x": [\n 1\r  ]\n}', '||'],
];

function snapshot(state, raw, getIndentation, syntaxTree) {
  // A standalone CR has one UTF-16 unit as either text or a line break.
  const map = projectedOffsets(raw);
  const indent = [];
  const nodes = [];
  const addIndent = pos => indent.push([map.byteAt(pos), getIndentation(state, pos)]);
  for (let number = 1; number <= state.doc.lines; number++) {
    const line = state.doc.line(number);
    addIndent(line.from);
    for (const match of line.text.matchAll(/[\r\[\]{}]/g)) addIndent(line.from + match.index + 1);
  }
  const cursor = syntaxTree(state).cursor();
  do nodes.push([cursor.name, map.byteAt(cursor.from), map.byteAt(cursor.to)]);
  while (cursor.next());
  return {raw, indent, nodes};
}

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-separators.'));
try {
  const {load} = pinnedModules(process.argv[2], scratch);
  const {EditorState, Text} = await load('@codemirror/state');
  const {getIndentation, syntaxTree} = await load('@codemirror/language');
  const {json} = await load('@codemirror/lang-json');
  for (const [name, raw, separator] of cases) {
    const doc = separator === null ? raw : Text.of(raw.split(/\r?\n/));
    let state = EditorState.create({doc, extensions: [json(), separator === null ? [] : EditorState.lineSeparator.of(separator)]});
    const before = snapshot(state, raw, getIndentation, syntaxTree);
    let edit = null, after = null;
    const digit = raw.indexOf('0');
    if (digit >= 0) {
      const unit = raw.slice(0, digit).replace(/\r\n/g, '\n').length;
      state = state.update({changes: {from: unit, to: unit + 1, insert: '12'}}).state;
      const byte = Buffer.byteLength(raw.slice(0, digit));
      edit = [byte, byte + 1, '12'];
      after = snapshot(state, raw.slice(0, digit) + '12' + raw.slice(digit + 1), getIndentation, syntaxTree);
    }
    console.log(JSON.stringify({name, separator, before, edit, after}));
  }
} finally {
  rmSync(scratch, {recursive: true, force: true});
}
