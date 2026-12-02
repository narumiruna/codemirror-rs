// node crates/parity-tests/tests/fixtures/stream_language_indent_overrides.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'stream-language-override-replay.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, getIndentation, IndentContext, StreamLanguage, syntaxTree} = await load('@codemirror/language');
    const language = StreamLanguage.define({
        startState: () => ({sum: 0}),
        token(stream, state) {
            state.sum += stream.indentation();
            stream.skipToEnd();
            return 'keyword';
        },
        indent(state) { return state.sum; },
    });
    for (const [name, lines, points] of [
        ['cold query starts in its chunk', ['P'.repeat(511), '  a', '    b', ' c'],
            [[2, 0], [2, 1], [3, 0], [4, 1], [1, 1]]],
        ['warm query retains its first line', [' p', '    ' + 'Q'.repeat(505), '  a', ' b'],
            [[1, 1], [2, 0], [3, 0], [4, 1]]],
        ['EOF can start after the last chunk', [' x', ' y'], [[2, 2], [2, 1], [1, 1], [2, 2]]],
        ['override origin expires past the scan distance', [' x', '  ' + 'a'.repeat(10000), '  y'],
            [[1, 0], [3, 0], [3, 1], [3, 2]]],
    ]) {
        const doc = lines.join('\n');
        let state = EditorState.create({doc, extensions: language});
        assert.equal(ensureSyntaxTree(state, state.doc.length, 5000)?.length, state.doc.length);
        state = state.update({}).state;
        assert.equal(syntaxTree(state).length, state.doc.length);
        const byte = pos => Buffer.byteLength(doc.slice(0, pos));
        const queries = points.map(([line, column]) => {
            const pos = state.doc.line(line).from + column;
            const calls = [];
            const result = getIndentation(new IndentContext(state, {overrideIndentation(at) {
                calls.push(byte(at));
                return 9;
            }}), pos);
            return {at: byte(pos), result, calls};
        });
        console.log(JSON.stringify({name, doc, queries}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
