// Replay Java's synchronous indent-on-input filter from SHA-512-pinned archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'java-indent-input-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Text, Transaction} = await load('@codemirror/state');
    const {indentOnInput} = await load('@codemirror/language');
    const {history, undo, redo, undoDepth, redoDepth} = await load('@codemirror/commands');
    const {javaLanguage} = await load('@codemirror/lang-java');

    for (const [name, top, marked, event] of [
        ['closer after lone CR', 'Program', 'class Café {\r\n  // 胡😀\r      |\n}\r\n', 'input.type'],
        ['completion after lone CR', 'ClassContent', 'void run() {\n  // 胡😀\r      |\r\n}\n', 'input.complete'],
        ['closer on an actual CRLF line', 'Program', 'class Café {\n  // 胡😀\r more\r\n      |', 'input.type'],
        ['paste on an actual LF line', 'ClassContent', 'void run() {\r\n  // 胡😀\r more\n      |', 'input.paste'],
    ]) for (const separator of [null, '\n', '\r\n', '||']) {
        const marker = marked.indexOf('|');
        const source = marked.replace('|', '');
        const {byteAt} = projectedOffsets(source);
        // Existing native Text retains LF and CRLF as breaks. With an explicit
        // policy, pre-split on these instead of splitting on the output separator.
        const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
        const head = marked.slice(0, marker).replace(/\r\n/g, '\n').length;
        const state = EditorState.create({doc, selection: {anchor: head}, extensions: [
            javaLanguage.configure({top}), history(), indentOnInput(),
            separator === null ? [] : EditorState.lineSeparator.of(separator),
        ]});
        const view = {state, dispatch(tr) { view.state = tr.state; }};
        const input = state.update({...state.replaceSelection('}'), userEvent: event,
            annotations: Transaction.time.of(1000)});
        view.dispatch(input);

        // Apply the pinned byte edits to the original text to keep mixed breaks.
        const changes = [];
        input.changes.iterChanges((from, to, _fromB, _toB, insert) => {
            assert.equal(insert.lines, 1);
            changes.push([byteAt(from), byteAt(to), Buffer.from(insert.toString())]);
        });
        let bytes = Buffer.from(source);
        for (const [from, to, insert] of changes.reverse()) {
            bytes = Buffer.concat([bytes.subarray(0, from), insert, bytes.subarray(to)]);
        }
        const result = bytes.toString();
        const normalize = text => text.replace(separator === null ? /\r\n?/g : /\r\n/g, '\n');
        assert.equal(view.state.doc.toString(), normalize(result));
        const snapshot = text => [projectedOffsets(text).byteAt(view.state.selection.main.head),
            undoDepth(view.state), redoDepth(view.state)];
        const applied = snapshot(result);
        assert(undo(view));
        assert.equal(view.state.doc.toString(), normalize(source));
        const undone = snapshot(source);
        assert(redo(view));
        assert.equal(view.state.doc.toString(), normalize(result));
        const redone = snapshot(result);
        console.log(JSON.stringify({name, top, source, separator, event, head: byteAt(head),
            result, applied, undone, redone}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
