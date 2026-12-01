// node state_stock_facet_values.mjs <archive-root> > state_stock_facet_values.jsonl
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-stock-facets.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {Compartment, EditorState, Facet} = await load('@codemirror/state');
    for (const [name, sequences] of [
        ['tabSize', [[4], [4], [], [8], [8, 2], [2, 8], [2], [4], []]],
        ['lineSeparator', [[], [], ['::'], ['::', '|'], ['::'], ['|', '::'], ['|'], [], []]],
        ['allowMultipleSelections', [[], [false], [true], [true], [false, true], [false], [false, false], [true], [true, false], []]],
    ]) {
        const policy = EditorState[name];
        const slot = new Compartment();
        const derived = Facet.define();
        const args = values => values.map(value => policy.of(value));
        let calls = 0;
        let state = EditorState.create({doc: 'é', extensions: [
            slot.of(args(sequences[0])), derived.compute([policy], () => ++calls),
        ]});
        const snapshot = () => [state.facet(policy) ?? null, state.facet(derived)[0]];
        const steps = [snapshot()];
        for (const values of sequences.slice(1)) {
            state = state.update({effects: slot.reconfigure(args(values))}).state;
            steps.push(snapshot());
        }
        console.log(JSON.stringify({name, sequences, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
