// node crates/parity-tests/tests/fixtures/autocomplete_insert_stored_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-complete-stored-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {insertCompletionText} = await load('@codemirror/autocomplete');
    const cases = [
        {name: 'insert keeps unmatched LF and CRLF', lines: ['🐙old tail'], marker: 'old', ends: ['old'], insert: 'a\nb||c\r\nz', count: 1},
        {name: 'equal flat prefixes can have different sliceDoc text', lines: ['é\r', 'end / é\r\nend / é\r', 'end'],
            marker: 'é\r\nend', ends: ['end','end','end'], insert: 'done', count: 2},
        {name: 'relative offsets count both content CR and the following LF', lines: ['abc\r', 'x // abcuvx'],
            marker: 'abc', ends: ['\nx','uvx'], insert: 'done', count: 2},
    ];
    for (const {name, lines, marker, ends, insert, count} of cases) {
        const doc = Text.of(lines), source = doc.toString(), separator = '||';
        const byte = (at, text = source) => Buffer.byteLength(text.slice(0, at));
        const main = 0, from = source.indexOf(marker), to = from + marker.length;
        let last = 0;
        const heads = ends.map(ending => {
            const found = source.indexOf(ending, last);
            assert(found >= 0);
            return last = found + ending.length;
        });
        const state = EditorState.create({doc, selection: EditorSelection.create(heads.map(pos => EditorSelection.cursor(pos)), main),
            extensions: [EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of(separator)]});
        const tr = state.update(insertCompletionText(state, insert, from, to));
        const updated = tr.newDoc.toString();
        const changes = [];
        tr.changes.iterChanges((from, to, _newFrom, _newTo, text) => {
            changes.push([byte(from), byte(to), text.toJSON()]);
        });
        assert.equal(changes.length, count);
        console.log(JSON.stringify({name, lines, separator, main, heads: heads.map(pos => byte(pos)), range: [byte(from), byte(to)], insert,
            expected: {changes, lines: tr.newDoc.toJSON(), carets: tr.newSelection.ranges.map(r => byte(r.head, updated)),
                main: tr.newSelection.mainIndex, event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView}}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
