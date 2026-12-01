// node crates/state/tests/fixtures/utf16_line_cursor.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-line-cursor.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2]), root);
  const {Text} = await load('@codemirror/state');
  const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
  const lines = ['', '\ud83d\ude00\r\n', '', '\n', '\ude00x', ''];
  const emit = (name, lines, range, skips) => {
    const text = Text.of(lines);
    const cursor = range ? text.iterLines(...range) : text.iterLines();
    const steps = skips.map(skip => {
      cursor.next(skip);
      return [units(cursor.value), cursor.done, cursor.lineBreak];
    });
    console.log(JSON.stringify({name, lines: lines.map(units), range, skips, steps}));
  };
  emit('empty document', [''], null, [0, 0, 0]);
  emit('empty lines and content LF', lines, null, Array(8).fill(0));
  emit('clip before next line', lines, [2, 5], Array(5).fill(0));
  emit('single empty line', lines, [3, 4], [0, 0, 0]);
  emit('through trailing empty line', lines, [4, 7], Array(5).fill(0));
  emit('equal endpoints', lines, [2, 2], [0, 0, 0]);
  emit('end before start', lines, [5, 1], [0, 0, 0]);
  emit('skip into surrogate then rewind raw cursor', lines, null, [2, 0, -7, 4, 0, 0, 0, 0, 0, -9]);
  emit('range skips and clipping before an empty line', lines, [2, 4], [-1, 1, 0, 0, -2]);
} finally {
  rmSync(root, {recursive: true, force: true});
}
