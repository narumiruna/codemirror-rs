// node crates/history/tests/fixtures/history_unit_facet.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'history-unit-facet.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {Compartment, EditorSelection, EditorState, Prec, Transaction} = await load('@codemirror/state');
    const {history, historyField, undo, redo, undoDepth, redoDepth} = await load('@codemirror/commands');
    // History's facet is private in JS. This is the provider slot in the
    // pinned history extension, not an API for applications to depend on.
    const facet = history()[1].facet;
    const fields = {history: historyField};
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const edit = (time, at, event = 'input.type', more = {}) => ({time, at, event, ...more});
    const cases = [
        {name: 'ordered OR, identities, missing keys and live replacement', preset: 'ordered', exact: true, ops: [
            edit(1000, 1), edit(1799, 3, 'input.type.c'), edit(2598, 4, 'input.type.b'),
            edit(2600, 5), edit(2601, 6, 'input.type.compose'), edit(3401, 7, 'input.type.c'),
            edit(3402, 8, 'input.type.c', {record: false}),
            edit(3403, 0, 'input.type.c', {configure: 'default'}),
            edit(3404, 1), edit(3410, 2, 'input.type', {configure: 'ordered'}),
            {time: 4000, select: 0}, {time: 4799, select: 1}, {time: 4800, select: 2},
            {restore: 'ordered'}, edit(799, 0, 'input.type.c'), 'undo',
            {restore: 'ordered'}, 'redo', edit(799, 0, 'input.type.c'),
            {time: 900, configure: 'absent'}, edit(1000, 1), 'undo', 'redo',
        ]},
        {name: 'computed inputs follow result document, including zero inputs', preset: 'dynamic', exact: true, ops: [
            edit(1000, 1), edit(1001, 3), edit(1002, 0, 'input.type.b'), edit(1003, 1),
            'undo', 'redo', {restore: 'dynamic'}, edit(1, 0, 'input.type.b'),
        ]},
        {name: 'depth uses max provided key and result policy on undo and redo', preset: 'large', replayDepth: true, ops: [
            ...Array.from({length: 46}, (_, i) => edit(1000 + i, 2 + i, 'input.paste')),
            ...Array(23).fill('undo'), {time: 5000, configure: 'large'}, 'redo', 'undo', 'redo',
        ]},
    ];
    for (const {name, preset, exact, replayDepth, ops} of cases) {
        const calls = [];
        const callback = (id, accept) => (tr, adjacent) => {
            const event = tr.annotation(Transaction.userEvent);
            calls.push({id, event, adjacent, time: tr.annotation(Transaction.time),
                start: tr.startState.doc.length, result: tr.state.doc.length,
                changes: JSON.stringify(tr.changes.toJSON())});
            return accept(event);
        };
        const a = callback('a', () => false), b = callback('b', event => event.endsWith('.b'));
        const c = callback('c', event => event.endsWith('.c')), last = callback('last', () => false);
        const duplicate = history({joinToEvent: a});
        const presets = {
            ordered: [history({newGroupDelay: 900, joinToEvent: a}), history({newGroupDelay: 800}),
                history({joinToEvent: b}), duplicate, Prec.high(duplicate), duplicate, history({joinToEvent: a}),
                history({joinToEvent: c}), history({joinToEvent: last})],
            default: history(), absent: [],
            dynamic: facet.computeN(['doc'], state => state.doc.length % 2 ? [{joinToEvent: a}, {joinToEvent: b}] : []),
            large: [history({minDepth: 40}), history({minDepth: 0})],
            small: [history({minDepth: 0}), history({minDepth: 2}), history()],
        };
        const slot = new Compartment();
        const extensions = key => [historyField, slot.of(presets[key]), EditorState.transactionExtender.of(tr => {
            if (replayDepth && ((tr.isUserEvent('undo') && tr.startState.doc.length === 26) ||
                    (tr.isUserEvent('redo') && tr.startState.doc.length === 25)))
                return {effects: slot.reconfigure(presets.small)};
            return null;
        })];
        let state = EditorState.create({doc: '😀', selection: {anchor: 1}, extensions: extensions(preset)});
        const steps = ops.map(op => {
            let replay = null;
            if (typeof op === 'string') {
                assert.equal(({undo, redo})[op]({state, dispatch(tr) {
                    replay = JSON.stringify(tr.changes.toJSON());
                    state = tr.state;
                }}), replay !== null);
            } else if (op.restore) {
                const saved = JSON.parse(JSON.stringify(state.toJSON(fields)));
                state = EditorState.fromJSON(saved, {extensions: extensions(op.restore)}, fields);
                assert.equal(JSON.stringify(state.toJSON(fields)), JSON.stringify(saved));
            } else {
                state = state.update({
                    changes: op.at === undefined ? undefined : {from: op.at, insert: '\ud83d'},
                    selection: op.select === undefined ? undefined : EditorSelection.cursor(op.select),
                    annotations: [Transaction.time.of(op.time), Transaction.addToHistory.of(op.record ?? true)],
                    userEvent: op.event ?? (op.select !== undefined ? 'select.pointer' : undefined),
                    effects: op.configure ? slot.reconfigure(presets[op.configure]) : undefined,
                }).state;
            }
            const field = state.toJSON(fields).history;
            return {op, replay, calls: calls.splice(0), doc: units(state.doc.toString()),
                selection: state.selection.toJSON(), depth: [undoDepth(state), redoDepth(state)],
                branches: [field.done.length, field.undone.length], history: exact ? JSON.stringify(field) : undefined};
        });
        console.log(JSON.stringify({name, preset, replayDepth: !!replayDepth, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
