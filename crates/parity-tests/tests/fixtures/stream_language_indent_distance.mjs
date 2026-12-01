// node stream_language_indent_distance.mjs <archive-root> > stream_language_indent_distance.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-stream-indent-distance.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, getIndentation, StreamLanguage, syntaxTree} = await load('@codemirror/language');
    let reads = 0, indents = 0;
    const language = StreamLanguage.define({
        startState: () => ({count: 0}),
        token(stream, state) {
            if (stream.peek() === '#') stream.skipToEnd();
            else stream.pos += stream.string.codePointAt(stream.pos) > 0xffff ? 2 : 1;
            reads++;
            state.count++;
            return 'keyword';
        },
        indent(state) {
            indents++;
            return state.count;
        },
    });
    for (const [name, prefix, atom, count, suffix, probes] of [
        ['ASCII first line', '', 'a', 12000, '', [9999, 10000, 10001, 11999, 12000]],
        ['supplementary first line', '', '😀', 5500, '', [4999, 5000, 5001, 5499]],
        ['first line before CRLF', '', 'a', 12000, '\r\nnext', [10000, 10001, 12000]],
        ['later line after CRLF', 'p'.repeat(512) + '\r\n', 'a', 12000, '', [10000, 10001, 10002, 11999]],
        ['one token covers the line', '#', 'a', 12000, '', [9999, 10000]],
        ['ordinary line inside the first chunk', 'prior\r\n', 'a', 6, '\nlast', [0, 1, 3, 6]],
        ['first line after a chunk boundary', 'p'.repeat(511) + '\r\n', 'a', 6, '\nlast', [0, 1, 2, 6]],
        ['supplementary scalar after a chunk boundary', 'p'.repeat(511) + '\n', '🦀', 4, '', [0, 1, 2, 4]],
        ['blank line starts the next chunk', 'p'.repeat(511) + '\n\n', 'a', 6, '', [0, 1, 2, 6]],
    ]) {
        const doc = prefix + atom.repeat(count) + suffix;
        let state = EditorState.create({doc, extensions: [language]});
        const end = state.doc.length;
        assert.equal(ensureSyntaxTree(state, end, 1000)?.length, end);
        state = state.update({}).state;
        assert.equal(syntaxTree(state).length, end);
        const normalizedPrefix = EditorState.create({doc: prefix}).doc.length;
        const queries = probes.map(probe => {
            const byte = Buffer.byteLength(prefix) + probe * Buffer.byteLength(atom);
            const pos = normalizedPrefix + probe * atom.length;
            reads = indents = 0;
            return {byte, column: getIndentation(state, pos), reads, indents};
        });
        console.log(JSON.stringify({name, prefix, atom, count, suffix, queries}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
