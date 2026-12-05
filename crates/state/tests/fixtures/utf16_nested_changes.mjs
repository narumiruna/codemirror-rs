// node crates/state/tests/fixtures/utf16_nested_changes.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-unit-nested-changes.'));
const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {ChangeSet, Compartment, EditorState, Text} = await load('@codemirror/state');
    let calls = 0;
    const sep = new Compartment();
    const state = EditorState.create({doc: 'A😀B::Z', selection: {anchor: 2}, extensions: [
        sep.of(EditorState.lineSeparator.of('::')),
        EditorState.changeFilter.of(() => { calls++; return true; }),
    ]});
    assert.equal(state.doc.length, 6);
    const prepared = ChangeSet.fromJSON([1, [1, '\udc00'], 0, 4]);
    function record(name, ...specs) {
        calls = 0;
        const tr = state.update(...specs);
        console.log(JSON.stringify({name, calls, wire: JSON.stringify(tr.changes.toJSON()),
            doc: tr.newDoc.toJSON().map(units), head: tr.newSelection.main.head,
            docChanged: tr.docChanged, lineBreak: tr.state.lineBreak}));
    }
    record('empty groups', {changes: [[[]], []]});
    record('raw siblings are one batch', {changes: [
        [{from: 2, insert: '\ud800'}], [], [{from: 2, insert: 'm'}],
        [{from: 5, to: 6, insert: Text.of(['x::', '\udc00'])}],
    ]});
    record('a prepared set keeps split unchanged sections', {changes: [[prepared], []]});
    record('ordered parts with overlap', {changes: [
        {from: 0, to: 1, insert: 'π::'}, [prepared, [{from: 2, to: 4, insert: 'B::'}]],
        {from: 1, to: 2, insert: '\ud801'},
    ], effects: sep.reconfigure(EditorState.lineSeparator.of('|'))});
    record('later sequential group uses its own base', {changes: {from: 0, insert: 'x::'}}, {
        sequential: true, changes: [{from: 1, to: 2, insert: '😀'},
            [ChangeSet.fromJSON([3, [1, 'y'], 4]), {from: 8, insert: '\udc01'}]],
    });
    calls = 0;
    assert.throws(() => state.update({changes: [[{from: 0, insert: 'x'}, ChangeSet.empty(7)]]}), /Mismatched change set length/);
    assert.equal(calls, 0);
    console.log(JSON.stringify({name: 'invalid prepared base', calls}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
