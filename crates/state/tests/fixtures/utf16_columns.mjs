// node crates/state/tests/fixtures/utf16_columns.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-columns.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {countColumn, findColumn} = await load('@codemirror/state');
  const units = str => Array.from({length: str.length}, (_, at) => str.charCodeAt(at));
  for (const text of ['', '\t', '\t\u0301a', 'x😀\t\u200dz\r\n', '\ud800 \udc00\tﬃ', '👩‍💻🇹🇼\t🇫🇮🇨', '\t\ufe0f\t\u200d😀']) {
    for (const tabSize of [1, 3, 4, 8]) {
      const count = Array.from({length: text.length + 2}, (_, at) => countColumn(text, tabSize, at));
      const find = Array.from({length: count.at(-1) + 2}, (_, column) =>
        [findColumn(text, column, tabSize), findColumn(text, column, tabSize, true)]);
      console.log(JSON.stringify({text: units(text), tabSize, count, find}));
    }
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
