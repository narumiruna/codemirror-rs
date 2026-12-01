// Offline replay: bwrap --unshare-net --dev-bind / / -- node crates/legacy-modes/tests/fixtures/lisp_indent_columns.mjs <archive directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-lisp-indent-columns.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {StringStream} = await load('@codemirror/streamparser');
    const cases = [
        ['edit-bmp', '(combineβ first\nsecond)\nafter'],
        ['edit-supplementary', '(combine🧪 first\nsecond)\nafter'],
        ['nested-fallback', '(combine "🧪" (call\r\nfirst)\r\nlast)\r\nafter'],
        ['nested-body', '(combine "🧪" (when enabled\nx)\nlast)\nafter'],
        ['tab-crosses-stop', '(f🧪\tfirst\nsecond)'],
        ['tab-absorbs-width', '(🧪\tfirst\nsecond)'],
    ];
    const unit = 2, tabSize = 4;
    for (const [mode, name] of [['commonlisp', 'commonLisp'], ['clojure', 'clojure']]) {
        const parser = (await import(pathToFileURL(join(root, 'mode', `${mode}.js`))))[name];
        for (const [id, source] of cases) {
            const state = parser.startState(unit);
            const indents = [];
            let offset = 0;
            for (const segment of source.split(/(?<=\n)/)) {
                const line = segment.replace(/\r?\n$/, '');
                indents.push([offset, parser.indent(state, line.trimStart(), {unit})]);
                const stream = new StringStream(line, tabSize, unit);
                while (!stream.eol()) {
                    stream.start = stream.pos;
                    parser.token(stream, state);
                    assert.ok(stream.pos > stream.start, `${mode}: ${id}`);
                }
                offset += Buffer.byteLength(segment);
            }
            console.log(JSON.stringify({mode, id, source, indents}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
