// node crates/state/tests/fixtures/transaction_spec_time.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const path = mkdtempSync(join(tmpdir(), 'transaction-spec-time-'));
const originalNow = Date.now;
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), path);
    const {EditorState, Transaction} = await load('@codemirror/state');
    const {name, version, integrity, commit} = pins.get('@codemirror/state');
    console.log(JSON.stringify({name, version, integrity, commit}));
    for (const mode of ['automatic', 'first explicit zero', 'late explicit time', 'empty specs', 'no filter', 'replacement', 'veto']) {
        const calls = [];
        const time = tr => tr.annotation(Transaction.time);
        const note = (hook, tr) => calls.push([hook, time(tr)]);
        let nextTime = 25000;
        Date.now = () => nextTime++;
        const state = EditorState.create({doc: '舟\nx', extensions: [
            EditorState.changeFilter.of(tr => { note('change', tr); return true; }),
            EditorState.transactionFilter.of(tr => {
                note('filter', tr);
                if (mode === 'replacement') return {changes: {from: 1, to: 1, insert: 'R'}, annotations: Transaction.time.of(37)};
                return mode === 'veto' ? [] : tr;
            }),
            EditorState.transactionExtender.of(tr => {note('extend', tr); return null;}),
        ]});
        const insert = {changes: {from: 1, insert: 'X'}};
        const spec = t => ({annotations: Transaction.time.of(t)});
        const specs = mode === 'empty specs' ? [] : mode === 'first explicit zero' ? [spec(0), insert, spec(65)]
            : mode === 'late explicit time' ? [insert, spec(65)] : mode === 'no filter' ? [{...insert, filter: false}]
            : ['replacement', 'veto'].includes(mode) ? [spec(11), insert] : [insert];
        const tr = state.update(...specs);
        const describe = value => value >= 25000 ? ['auto', value - 25000] : value;
        console.log(JSON.stringify({mode, time: describe(time(tr)), text: tr.newDoc.toString(),
            hooks: calls.map(([hook, t]) => [hook, describe(t)])}));
    }
} finally {
    Date.now = originalNow;
    rmSync(path, {recursive: true, force: true});
}
