// Replay: node crates/legacy-modes/tests/fixtures/python_bracket_columns.mjs <archive directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(homedir(), '.cache', 'legacy-python-brackets.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    // Require the complete dependency closure before the helper can install anything.
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {cython, mkPython, python} = await import(pathToFileURL(join(root, 'mode', 'python.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const modes = {python, cython, configured: mkPython({hangingIndent: 5})};
    const edit = prefix => `\tf("${prefix}", g(first,\r\nnext,\r\n),\r\n)\r\n# after`;
    const cases = [
        ['edit-bmp', 'configured', edit('β')],
        ['edit-supplementary', 'configured', edit('🧪')],
        ['aligned-list', 'python', 'f("🧪😺", [first,\nnext,\n],\n)'],
        ['aligned-dict', 'cython', 'f("🧪", {"a": 1,\n"b": 2,\n},\n)'],
        ['tab-crosses-stop', 'python', 'f("🧪🧪"\t, g(first,\nnext,\n),\n)'],
        ['tab-absorbs-width', 'python', 'f("🧪"\t, g(first,\nnext,\n),\n)'],
        ['unaligned-call', 'configured', 'f("🧪", g( # note\nfirst,\n),\n)'],
        ['supplementary-after-opener', 'python', 'f("🧪",\nnext,\n)'],
    ];
    const unit = 2, tabSize = 4;
    for (const [id, mode, source] of cases) {
        const parser = modes[mode];
        const state = parser.startState(unit);
        const indents = [];
        const tokens = [];
        let offset = 0;
        for (const segment of source.split(/(?<=\n)/)) {
            const line = segment.replace(/\r?\n$/, '');
            indents.push([offset, parser.indent(state, line.trimStart(), {unit})]);
            const stream = new StringStream(line, tabSize, unit);
            while (!stream.eol()) {
                stream.start = stream.pos;
                const style = parser.token(stream, state);
                assert.ok(stream.pos > stream.start && stream.pos <= line.length, id);
                const from = offset + Buffer.byteLength(line.slice(0, stream.start));
                const to = offset + Buffer.byteLength(line.slice(0, stream.pos));
                tokens.push([from, to, style]);
            }
            offset += Buffer.byteLength(segment);
        }
        console.log(JSON.stringify({id, mode, source, indents, tokens}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
