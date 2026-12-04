// node crates/collab/tests/fixtures/collab_utf16_full_effect_mapping.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(realpathSync(tmpdir()), 'collab-full-effect-mapping.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {Annotation, ChangeSet, EditorSelection, EditorState, StateEffect} = await load('@codemirror/state');
    const {collab, receiveUpdates} = await load('@codemirror/collab');
    const calls = [];
    const mark = StateEffect.define({map(label, changes) {
        const map = changes instanceof ChangeSet ? JSON.stringify(changes.toJSON()) : 'desc';
        calls.push(`${label}:${changes.length}->${changes.newLength}:${map}`);
        return label;
    }});
    const note = Annotation.define();
    const first = mark.of('first'), second = mark.of('second');
    const make = (extensions, selection) => EditorState.create({doc: 'a', extensions, selection});
    const b = {from: 1, insert: 'b'}, x = {from: 0, insert: 'x'};
    const report = (name, doc, effects, originals) => {
        assert.equal(effects.length, originals.length);
        effects.forEach((effect, i) => assert.equal(effect, originals[i]));
        console.log([name, JSON.stringify(doc.toJSON()), calls.splice(0).join(';')].join('\t'));
    };

    const receiving = make([collab({clientID: 'local'}), EditorState.transactionExtender.of(() => {
        calls.push('extender');
        return {annotations: note.of(true)};
    })]);
    const receipt = receiveUpdates(receiving, [{clientID: 'peer', changes: receiving.changes(b), effects: [first]}]);
    assert.equal(receipt.annotation(note), true);
    report('receive-extender', receipt.newDoc, receipt.effects, [first]);

    const plain = make([]);
    const sequential = plain.update({effects: [first]}, {changes: b, sequential: true});
    report('sequential', sequential.newDoc, sequential.effects, [first]);
    const simultaneous = plain.update({changes: x, effects: [first]}, {changes: b, effects: [second]});
    report('simultaneous', simultaneous.newDoc, simultaneous.effects, [first, second]);

    const filtered = make(EditorState.changeFilter.of(() => false)).update({changes: b, effects: [first]});
    report('filtered', filtered.newDoc, filtered.effects, [first]);

    const ranges = make(EditorState.allowMultipleSelections.of(true), EditorSelection.create([
        EditorSelection.cursor(0), EditorSelection.cursor(1),
    ]));
    const edit = ranges.changeByRange(range => ({
        changes: range.from ? b : x, range, effects: [range.from ? second : first],
    }));
    report('range-edit', edit.changes.apply(ranges.doc), edit.effects, [first, second]);
} finally {
    rmSync(root, {recursive: true, force: true});
}
