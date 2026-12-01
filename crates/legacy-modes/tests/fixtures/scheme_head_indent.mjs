// Capture with: node crates/legacy-modes/tests/fixtures/scheme_head_indent.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'legacy-scheme-head-indent.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {scheme} = await import(pathToFileURL(join(root, 'mode', 'scheme.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    for (const [id, source] of [
        ['supplementary-head', '(🧪 first\nsecond)\nafter'],
        ['bmp-head', '(β first\nsecond)\nafter'],
        ['bracketed-head', '[foo🧪 first\nsecond]\nafter'],
        ['tabbed-head', '\t(🧪\tfirst\r\n\tsecond)\r\nafter'],
        ['nested-contexts', "'(🧪 first\n  [β🧪 value\n      more]\n  last)\nend"],
        ['head-before-comment', '(🧪 ; no argument\nnext)'],
        ['head-at-eol', '(🧪\nnext)'],
        ['special-form', '(let ([name "🧪"])\nname)'],
    ]) {
        const state = scheme.startState(2);
        const indents = [];
        let offset = 0;
        for (const segment of source.split(/(?<=\n)/)) {
            const line = segment.replace(/\r?\n$/, '');
            indents.push([offset, scheme.indent(state, line.trimStart(), {unit: 2})]);
            const stream = new StringStream(line, 4, 2);
            while (!stream.eol()) {
                stream.start = stream.pos;
                scheme.token(stream, state);
                assert.ok(stream.pos > stream.start);
            }
            offset += Buffer.byteLength(segment);
        }
        console.log(JSON.stringify({id, source, indents}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
