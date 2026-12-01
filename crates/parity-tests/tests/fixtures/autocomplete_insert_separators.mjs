// From the repository root:
// node crates/parity-tests/tests/fixtures/autocomplete_insert_separators.mjs ARCHIVES | diff - crates/parity-tests/tests/fixtures/autocomplete_insert_separators.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node autocomplete_insert_separators.mjs ARCHIVES');
const scratch = mkdtempSync(join(tmpdir(), 'autocomplete-insert-separators-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Transaction} = await modules.load('@codemirror/state');
    const {insertCompletionText} = await modules.load('@codemirror/autocomplete');
    const arm = (name, insert, separator = null, mirrored = false) => ({name, insert, separator, mirrored});
    for (const {name, insert, separator, mirrored} of [
        arm('default CRLF and CR', 'café\r\n🧩\rend'),
        arm('explicit CRLF leaves lone CR in line content', 'café\r\n🧩\rend', '\r\n'),
        arm('empty separator uses defaults', 'café\r\n🧩\rend', ''),
        arm('exact separator mirrors matching ranges', 'café::🧩::', '::', true),
        arm('literal separators without a configured policy', 'café::🧩::'),
    ]) {
        const doc = mirrored ? 'caX ñ caY zzZ' : '🦀 caX';
        // The source's end is at main.from, so also replace the reversed main
        // selection and the matching secondary selection, but not the last one.
        const selection = mirrored
            ? EditorSelection.create([EditorSelection.range(2, 3), EditorSelection.range(9, 8), EditorSelection.range(12, 13)], 1)
            : EditorSelection.create([EditorSelection.range(5, 5)]);
        const extensions = [EditorState.allowMultipleSelections.of(true)];
        if (separator !== null) extensions.push(EditorState.lineSeparator.of(separator));
        const state = EditorState.create({doc, selection, extensions});
        const to = selection.main.from, from = to - 2;
        const tx = state.update(insertCompletionText(state, insert, from, to));
        const output = tx.newDoc.toString();
        const byte = (text, pos) => Buffer.byteLength(text.slice(0, pos));
        const ranges = (text, selection) => selection.ranges.map(({anchor, head}) =>
            [byte(text, anchor), byte(text, head)]);
        const changes = [];
        tx.changes.iterChanges((start, end, _from, _to, inserted) => {
            changes.push([byte(doc, start), byte(doc, end), inserted.toString()]);
        });
        console.log(JSON.stringify({name, doc, separator, insert, from: byte(doc, from), to: byte(doc, to),
            before: ranges(doc, selection), main: selection.mainIndex, changes, output,
            after: ranges(output, tx.newSelection), afterMain: tx.newSelection.mainIndex,
            slice: tx.state.sliceDoc(), lines: tx.newDoc.lines,
            userEvent: tx.annotation(Transaction.userEvent), scroll: tx.scrollIntoView}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
