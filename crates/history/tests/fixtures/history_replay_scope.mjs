// node crates/history/tests/fixtures/history_replay_scope.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'history-replay-scope.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, StateEffect, Transaction} = await load('@codemirror/state');
    const {history, undo, redo, undoSelection, redoSelection, undoDepth, redoDepth,
        canUndoSelection, canRedoSelection, invertedEffects} = await load('@codemirror/commands');
    const commands = {undo, redo, undoSelection, redoSelection};
    const marker = StateEffect.define(), observed = StateEffect.define();
    const cases = [
        ['effect', 'é\r\n🤖\r尾', ['undo', 'redo', 'undo']],
        ['selection', '甲\r\n😀\r尾', ['undoSelection', 'redoSelection', 'undoSelection']],
        ['edit', 'abc', ['undo', 'redo']],
    ];
    for (const [kind, source, names] of cases) {
        const calls = [];
        function probe(hook, tr) {
            const end = tr.startState.doc.length;
            const atEnd = tr.changes.mapPos(end, 1) === tr.changes.newLength;
            let pastEnd = false;
            try {
                tr.changes.mapPos(end + 1, 1);
                pastEnd = true;
            } catch (error) {
                assert(error instanceof RangeError);
            }
            calls.push([hook, atEnd, pastEnd]);
            return atEnd && !pastEnd;
        }
        let state = EditorState.create({doc: source, extensions: [history(),
            EditorState.transactionFilter.of(tr => {
                if (tr.isUserEvent('select.undo') || tr.isUserEvent('select.redo')) probe('filter', tr);
                return tr;
            }),
            EditorState.transactionExtender.of(tr => {
                const event = tr.annotation(Transaction.userEvent);
                if (!['undo', 'redo', 'select.undo', 'select.redo'].includes(event)) return null;
                return probe('extender', tr) ? {effects: observed.of(1)} : null;
            }),
            invertedEffects.of(tr => tr.effects.filter(e => e.is(marker)).map(e => marker.of(-e.value))),
        ]});
        state = state.update({annotations: Transaction.time.of(1000), ...{
            effect: {effects: marker.of(7)},
            selection: {selection: {anchor: state.doc.length}},
            edit: {changes: {from: 0, to: 1, insert: 'XY'}},
        }[kind]}).state;
        const steps = [];
        for (const command of names) {
            let accepted = null;
            assert(commands[command]({state, dispatch(tr) {
                assert.equal(accepted, null);
                state = tr.state;
                accepted = {event: tr.annotation(Transaction.userEvent), effects: tr.effects.map(effect => {
                    assert(effect.is(marker) || effect.is(observed));
                    return [effect.is(marker) ? 'marker' : 'observed', effect.value];
                })};
            }}));
            const doc = kind === 'edit' ? state.doc.toString() : source;
            assert.equal(state.doc.toString(), doc.replace(/\r\n?/g, '\n'));
            steps.push({command, accepted, doc, head: projectedOffsets(doc).byteAt(state.selection.main.head),
                depth: [undoDepth(state), redoDepth(state)], canSelect: [canUndoSelection(state), canRedoSelection(state)],
                calls: calls.splice(0)});
        }
        console.log(JSON.stringify({kind, source, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
