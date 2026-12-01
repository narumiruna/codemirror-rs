// node crates/history/tests/fixtures/history_configured_effects.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'history-configured-effects.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {ChangeSet, EditorState, StateEffect, Transaction} = await load('@codemirror/state');
    const {history, undo, redo, undoDepth, redoDepth, invertedEffects} = await load('@codemirror/commands');
    const marker = StateEffect.define({map: (pos, changes) => pos <= changes.length ? changes.mapPos(pos, 1) : undefined});
    const cases = [
        {name: 'predicate keeps a stale positional effect out of the previous group', guard: false,
            commands: [{insert: 'x'}, {point: 4}, 'undo', 'undo', 'redo', 'redo']},
        {name: 'inverter does not record a stale positional effect', guard: true,
            commands: [{point: 3}, 'undo', 'redo']},
        {name: 'a valid end position can join and maps across prior and unrecorded edits', guard: true,
            commands: [{insert: 'x'}, {point: 3}, {insert: '!', unrecorded: true}, 'undo', 'redo']},
    ];
    for (const {name, guard, commands} of cases) {
        let calls = [];
        const event = tr => tr.annotation(Transaction.userEvent);
        const inBounds = (tr, pos) => pos <= tr.changes.length;
        const effects = tr => tr.effects.filter(effect => effect.is(marker));
        const doc = 'ab';
        let state = EditorState.create({doc, extensions: [history({joinToEvent(tr, adjacent) {
            const point = effects(tr)[0]?.value;
            if (point === undefined) return adjacent;
            const valid = inBounds(tr, point);
            calls.push(['join', event(tr), valid, adjacent]);
            return valid;
        }}), invertedEffects.of(tr => effects(tr).filter(effect => {
            const valid = inBounds(tr, effect.value);
            calls.push(['invert', event(tr), valid]);
            return !guard || valid;
        }))]});
        const steps = commands.map((command, i) => {
            let replay = null;
            if (typeof command === 'string') {
                const handled = (command === 'undo' ? undo : redo)({state, dispatch(tr) {
                    replay = effects(tr).map(effect => effect.value);
                    state = tr.state;
                }});
                assert.equal(handled, replay !== null);
            } else {
                const changes = command.insert !== undefined ? {from: 0, insert: command.insert}
                    : ChangeSet.empty(state.doc.length);
                state = state.update({changes, userEvent: 'input.type',
                    effects: command.point === undefined ? [] : marker.of(command.point),
                    annotations: [Transaction.time.of(1000 + i), Transaction.addToHistory.of(!command.unrecorded)],
                }).state;
            }
            const result = {doc: state.doc.toString(), depth: [undoDepth(state), redoDepth(state)], replay, calls};
            calls = [];
            return {command, result};
        });
        console.log(JSON.stringify({name, guard, doc, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
