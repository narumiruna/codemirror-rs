// Capture with capture_browser_fixture.mjs and the pinned @codemirror/autocomplete.
import {EditorSelection, EditorState} from '@codemirror/state';
import {insertCompletionText} from '@codemirror/autocomplete';

const bytes = new TextEncoder();
const byteAt = (text, pos) => bytes.encode(text.slice(0, pos)).length;
const rows = [];
for (const {name, doc, carets, main, from, to} of [
    {name: 'range after caret', doc: '🦀key éAkey plain', carets: [0, 6, 12], main: 0, from: 2, to: 5},
    {name: 'range before caret', doc: 'keyéA key🦀 skipxx', carets: [5, 11, 18], main: 1, from: 6, to: 9},
    {name: 'zero-width range after caret', doc: 'éA! 🦀! xy!', carets: [0, 4, 8], main: 0, from: 2, to: 2},
]) {
    const selection = EditorSelection.create(carets.map(pos => EditorSelection.cursor(pos)), main);
    const state = EditorState.create({doc, selection, extensions: EditorState.allowMultipleSelections.of(true)});
    const insert = '日本';
    const tx = state.update(insertCompletionText(state, insert, from, to));
    const changes = [];
    tx.changes.iterChanges((start, end, _from, _to, text) => {
        changes.push([byteAt(doc, start), byteAt(doc, end), text.toString()]);
    });
    const output = tx.newDoc.toString();
    rows.push({name, doc, carets: carets.map(pos => byteAt(doc, pos)), main,
        from: byteAt(doc, from), to: byteAt(doc, to), insert, changes, output,
        after: tx.newSelection.ranges.map(range => byteAt(output, range.head)),
        afterMain: tx.newSelection.mainIndex});
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
