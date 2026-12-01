// node stream_language_eof_indent.mjs <archive-root> > stream_language_eof_indent.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-stream-eof-indent.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {StreamLanguage, ensureSyntaxTree, getIndentation, syntaxTree} = await load('@codemirror/language');
    let reads = 0;
    const language = StreamLanguage.define({
        startState: () => ({count: 0}),
        blankLine(state) { state.count += 100; },
        token(stream, state) {
            if (stream.peek() === '#') stream.skipToEnd();
            else stream.pos += stream.string.codePointAt(stream.pos) > 0xffff ? 2 : 1;
            reads++;
            state.count++;
            return 'keyword';
        },
        indent(state) { return state.count; },
    });
    function snapshot(state) {
        const end = state.doc.length;
        assert.equal(ensureSyntaxTree(state, end, 1000)?.length, end);
        state = state.update({}).state;
        assert.equal(syntaxTree(state).length, end);
        reads = 0;
        return [state, {column: getIndentation(state, end), reads}];
    }
    for (const [name, prefix, atom, count, suffix, append] of [
        ['long final line', '', 'a', 12000, '', 'z'],
        ['long UTF-16 final line after CRLF', 'header\r\n', '🦀', 5500, '', '\nend'],
        ['one token crosses the line limit', '', 'a', 9999, '#comment'],
        ['short final line', 'header\n\n', 'x', 3, '', 'z'],
        ['trailing empty line', '', 'x', 3, '\n'],
        ['empty document', '', '', 0, '', 'z'],
    ]) {
        const doc = prefix + atom.repeat(count) + suffix;
        const [state, cold] = snapshot(EditorState.create({doc, extensions: [language]}));
        const edit = append === undefined ? undefined : {at: Buffer.byteLength(doc), append};
        const edited = edit && snapshot(state.update({changes: {from: state.doc.length, insert: append}}).state)[1];
        console.log(JSON.stringify({name, prefix, atom, count, suffix, cold, edit, edited}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
