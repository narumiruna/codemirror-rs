// node crates/parity-tests/tests/fixtures/utf16_view_batch.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-view-batch.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, Text, Transaction} = await load('@codemirror/state');
    const {EditorView, ViewUpdate} = await load('@codemirror/view');
    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
    const snapshot = (name, steps, skip) => {
        const start = EditorState.create({doc: Text.of(['\ud83d\ude00a', '\ud800b']),
            extensions: EditorState.lineSeparator.of('||'), selection: {anchor: 1}});
        const transactions = [];
        let state = start;
        for (const step of steps) {
            // Only the rejection control starts a step from the wrong snapshot.
            const base = skip && transactions.length ? start : state;
            const tr = base.update({changes: step.change, selection: step.selection, userEvent: step.event,
                effects: (step.messages || []).map(message => EditorView.announce.of(message)),
                scrollIntoView: !!step.reveal});
            transactions.push(tr);
            state = tr.state;
        }
        // Preserve the pinned validation and state replacement. Skip DOM drawing.
        const view = Object.assign(Object.create(EditorView.prototype), {viewState: {state: start},
            updateState: 0, destroyed: true});
        const update = skip ? null : ViewUpdate.create(view, state, transactions);
        if (skip) assert.throws(() => view.update(transactions), RangeError);
        else view.update(transactions);
        const inputs = steps.map(step => ({...step,
            change: step.change && {...step.change, insert: units(step.change.insert || '')},
            messages: (step.messages || []).map(units)}));
        console.log(JSON.stringify({name, steps: inputs, rejected: !!skip,
            lines: view.state.doc.toJSON().map(units), selection: view.state.selection.main.head,
            report: update && {docChanged: update.docChanged, selectionSet: update.selectionSet,
                changes: JSON.stringify(update.changes.toJSON()), ranges: update.changedRanges.map(r => [r.fromA, r.toA, r.fromB, r.toB]),
                steps: transactions.map(tr => ({event: tr.annotation(Transaction.userEvent) || null,
                    changed: tr.docChanged, reveal: tr.scrollIntoView, selectionSet: !!tr.selection,
                    messages: tr.effects.map(effect => units(effect.value))}))}}));
    };
    snapshot('mapped selection at a split pair', [{change: {from: 1, insert: '||X'}, event: 'input.type'}]);
    snapshot('explicit unchanged selection and no document edit', [{selection: {anchor: 1}, reveal: true}]);
    snapshot('cancelled inserted text in two transactions', [{change: {from: 1, insert: '\udc00'}, messages: ['first\ud800']},
        {change: {from: 1, to: 2}, messages: ['second', 'last\udc00']}]);
    snapshot('composed edits and explicit selection', [{change: {from: 0, to: 1, insert: 'q'}, event: 'input'},
        {change: {from: 4, insert: '\udc00||z'}, selection: {anchor: 3}, reveal: true, event: 'select'}]);
    snapshot('equal replacement still changes geometry', [{change: {from: 4, to: 5, insert: '\ud800'}}]);
    snapshot('wrong transaction chain', [{change: {from: 0, to: 1, insert: 'w'}}, {selection: {anchor: 2}}], true);
} finally {
    rmSync(root, {recursive: true, force: true});
}
