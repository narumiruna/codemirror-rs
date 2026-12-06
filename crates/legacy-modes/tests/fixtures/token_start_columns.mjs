// Replay: node crates/legacy-modes/tests/fixtures/token_start_columns.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const cases = [
    ...['javascript', 'haxe'].map(module => ({
        module,
        modes: module === 'haxe' ? ['haxe'] : ['javascript', 'json', 'jsonld', 'typescript'],
        inputs: [
            ['crlf-edit', '["β", [1,\r\n2\r\n]\r\n]'],
            ['tab-stop-edit', '\t["βxx",\t[1,\n2\n]\n]', 8, 3],
            ['unaligned', '["🧪", [\n1\n]\n]'],
        ],
    })),
    {
        module: 'scheme', modes: ['scheme'], inputs: [
            ['nested-list', '(list "β"\t(list 1\r\n2)\r\n3)'],
            ['nested-special-form', '(list "β" (let ([n 1])\n n)\n 2)'],
        ],
    },
    {
        module: 'cobol', modes: ['cobol'], inputs: [
            ['identification-start', '       DISPLAY "β"'.padEnd(71) + 'DISPLAY'],
            ['identification-end', '       DISPLAY "β"'.padEnd(79) + 'DISPLAY'],
        ],
    },
];

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'legacy-token-start-columns.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {StringStream} = await load('@codemirror/streamparser');
    const {EditorState} = await load('@codemirror/state');
    const {StreamLanguage, getIndentation, indentUnit} = await load('@codemirror/language');
    for (const {module, modes, inputs} of cases) {
        const exports = await import(pathToFileURL(join(root, 'mode', `${module}.js`)));
        for (const mode of modes) for (const [id, source, tabSize = 4, unit = 2] of inputs) {
            const parser = exports[mode];
            const extensions = [StreamLanguage.define(parser), EditorState.tabSize.of(tabSize),
                indentUnit.of(' '.repeat(unit))];
            const create = doc => EditorState.create({doc, extensions});
            const indentsAt = state => Array.from({length: state.doc.lines}, (_, i) =>
                getIndentation(state, state.doc.line(i + 1).from));
            const snapshot = (source, state) => {
                const columns = indentsAt(state);
                const tokens = [], indents = [];
                const raw = parser.startState(unit);
                let offset = 0;
                for (const [i, segment] of source.split(/(?<=\n)/).entries()) {
                    const line = segment.replace(/\r?\n$/, '');
                    const byte = pos => offset + Buffer.byteLength(line.slice(0, pos));
                    indents.push([offset, columns[i]]);
                    const stream = new StringStream(line, tabSize, unit);
                    while (!stream.eol()) {
                        stream.start = stream.pos;
                        const style = parser.token(stream, raw);
                        assert.ok(stream.pos > stream.start && stream.pos <= line.length);
                        assert.ok(!/[\uDC00-\uDFFF]/.test(line.charAt(stream.pos)), 'token splits a scalar');
                        tokens.push([byte(stream.start), byte(stream.pos), style ?? null]);
                    }
                    offset += Buffer.byteLength(segment);
                }
                return {source, tokens, indents};
            };
            const state = create(source);
            const before = snapshot(source, state);
            const from = source.indexOf('β');
            let edit = null;
            if (from !== -1) {
                const updated = state.update({changes: {from, to: from + 1, insert: '🧪'}}).state;
                const editedSource = source.replace('β', '🧪');
                const after = snapshot(editedSource, updated);
                assert.deepEqual(after, snapshot(editedSource, create(editedSource)), `${mode}/${id}: edit`);
                const repaired = updated.update({changes: {from, to: from + 2, insert: 'β'}}).state;
                assert.deepEqual(indentsAt(repaired), indentsAt(state), `${mode}/${id}: repair`);
                edit = {from: Buffer.byteLength(source.slice(0, from)), old: 'β', insert: '🧪', after};
            }
            console.log(JSON.stringify({id, module, mode, tabSize, unit, before, edit}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
