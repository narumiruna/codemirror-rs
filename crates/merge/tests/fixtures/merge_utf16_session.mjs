// From the repository root, using only the local npm archives:
// node crates/merge/tests/fixtures/merge_utf16_session.mjs <archive-dir>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const codes = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const string = codes => String.fromCharCode(...codes);
const pad = '='.repeat(1400);
const lines = doc => Array.from({length: doc.lines}, (_, i) => {
    const {text} = doc.line(i + 1);
    return text === pad ? [[61], pad.length] : [codes(text), 1];
});
const range = ({fromA, toA, fromB, toB}) => [fromA, toA, fromB, toB];
const snapshot = chunks => chunks.map(ch => ({range: range(ch), end: [ch.endA, ch.endB],
    relative: ch.changes.map(range), absolute: ch.changes.map(c => [c.fromA + ch.fromA,
        c.toA + ch.fromA, c.fromB + ch.fromB, c.toB + ch.fromB]), precise: ch.precise}));
const input = (from, to, insert = '') => ({from, to, insert: codes(insert)});
const eof = 5 + pad.length + 1 + 6;

const cases = [
    {name: 'ordered accepted edits', docs: [['a😀z', pad, 'tail \udc01'], ['a😀z', pad, 'tail \ud800']],
        separators: ['\n', '\n'], steps: [
            {side: 0, edits: [
                {event: 'input.split', changes: [input(2, 3), input(eof - 1, eof, 'blocked')], selection: eof + 5},
                {event: 'input.rewrite', changes: [input(0, 1, 'ignored')]},
            ]},
            // The first edit would rebuild the tail on its own. The accepted
            // pair composes to an empty change set and must keep both lists.
            {side: 0, edits: [
                {changes: [input(eof + 1, eof + 1, '\ud800')]},
                {changes: [input(eof + 1, eof + 2)]},
            ]},
            {side: 1, edits: [{changes: [input(1, 2, '\udc00++')]}]},
            {side: 1, revert: 0}, // Rejected by B's change filter.
            {side: 0, revert: 0}, // Accept B's first line, including the lone low units.
            {side: 1, revert: 0}, // Accept A's tail, clamping the virtual end to EOF.
        ]},
    {name: 'copy through distinct separators', docs: [['same', 'left \ud800', 'keep'], ['same', 'right \udc00', 'keep']],
        separators: ['\r\n', '\n'], steps: [{side: 1, revert: 0}]},
];

assert.equal(process.argv.length, 3);
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'merge-utf16-session.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const name of ['@codemirror/merge', '@codemirror/language', '@codemirror/state',
        '@codemirror/streamparser', '@codemirror/view', '@lezer/common', '@lezer/highlight',
        '@lezer/lr', '@marijn/find-cluster-break', 'crelt', 'style-mod', 'w3c-keyname']) {
        const pin = pins.get(name);
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pin.version}.tgz`);
        assert.ok(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/merge').version, '6.13.0');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {Chunk} = await load('@codemirror/merge');
    const {ChangeSet, EditorState, Text, Transaction} = await load('@codemirror/state');
    const config = {scanLimit: 500};
    function accepted(tr) {
        const changes = [];
        tr.changes.iterChanges((a, ae, b, be, insert) => changes.push([a, ae, b, be, lines(insert)]), true);
        const {anchor, head} = tr.state.selection.main;
        return {changes, selection: [anchor, head], event: tr.annotation(Transaction.userEvent) ?? null};
    }
    for (const {name, docs, separators, steps} of cases) {
        const states = docs.map((doc, side) => EditorState.create({doc: Text.of(doc), extensions: [
            EditorState.lineSeparator.of(separators[side]),
            EditorState.changeFilter.of(tr => {
                if (side === 0 && tr.isUserEvent('input.split')) {
                    const {from, to} = tr.startState.doc.line(3);
                    return [from, to];
                }
                return !(side === 1 && tr.isUserEvent('revert') && tr.changes.desc.touchesRange(0, 1));
            }),
            EditorState.transactionFilter.of(tr => side === 0 && tr.isUserEvent('input.rewrite') ? {
                changes: {from: 1, insert: '\udfff!'}, selection: {anchor: 3}, annotations: tr.annotations,
            } : tr),
        ]}));
        let chunks = Chunk.build(states[0].doc, states[1].doc, config);
        const initial = {docs: states.map(s => lines(s.doc)), chunks: snapshot(chunks)};
        const updates = steps.map(step => {
            const {side, edits, revert} = step;
            const start = states[side];
            const transactions = [];
            if (revert !== undefined) {
                // MergeView.revertClicked's non-DOM path: source slice and
                // separator, then a normal filtered destination transaction.
                const src = states[1 - side];
                const [from, to, srcFrom, srcTo] = side === 0 ? range(chunks[revert]) :
                    [chunks[revert].fromB, chunks[revert].toB, chunks[revert].fromA, chunks[revert].toA];
                let insert = src.sliceDoc(srcFrom, Math.max(srcFrom, srcTo - 1));
                if (srcFrom !== srcTo && to <= start.doc.length) insert += src.lineBreak;
                transactions.push(start.update({changes: {from, to: Math.min(start.doc.length, to), insert},
                    userEvent: 'revert'}));
            } else {
                let next = start;
                for (const {event, changes, selection} of edits) {
                    const tr = next.update({userEvent: event,
                        changes: changes.map(ch => ({...ch, insert: string(ch.insert)})),
                        selection: selection === undefined ? undefined : {anchor: selection}});
                    transactions.push(tr);
                    next = tr.state;
                }
            }
            // MergeView.dispatch's chunk update: compose accepted transactions
            // on the edited side, then use the last result and unchanged peer.
            states[side] = transactions.at(-1).state;
            const old = chunks;
            if (transactions.some(tr => tr.docChanged)) {
                const changes = transactions.reduce((all, tr) => all.compose(tr.changes), ChangeSet.empty(start.doc.length));
                chunks = (side === 0 ? Chunk.updateA : Chunk.updateB)(old, states[0].doc, states[1].doc, changes, config);
            }
            return {...step, accepted: transactions.map(accepted), docs: states.map(s => lines(s.doc)),
                chunks: snapshot(chunks), retained: chunks.map(ch => old.findIndex(prev => prev.changes === ch.changes))};
        });
        if (name === 'ordered accepted edits') {
            assert.deepEqual(updates[0].accepted[0].changes, [[2, 3, 2, 2, [[[], 1]]]]);
            assert.deepEqual(updates[0].docs[0][0][0], [97, 57343, 33, 55357, 122]);
            assert.deepEqual(updates.slice(0, 5).map(u => u.retained), [[-1, 0], [0, 1], [-1, 1], [0, 1], [1]]);
            assert.deepEqual(updates[3].accepted[0].changes, []);
            assert.deepEqual(updates[4].docs[0][0][0], [97, 56320, 43, 43, 56832, 122]);
            assert.deepEqual(updates[5].docs[1].at(-1)[0], [116, 97, 105, 108, 32, 56321]);
            assert.deepEqual(updates[5].chunks, []);
        } else {
            assert.deepEqual(updates[0].docs[1][1][0], [108, 101, 102, 116, 32, 55296, 13]);
        }
        console.log(JSON.stringify({name, separators: separators.map(codes), initial, updates}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
