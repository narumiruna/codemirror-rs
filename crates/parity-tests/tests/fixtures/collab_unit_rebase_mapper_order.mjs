// node crates/parity-tests/tests/fixtures/collab_unit_rebase_mapper_order.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'collab-rebase-mapper-order-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {ChangeSet, StateEffect} = await load('@codemirror/state');
    const {rebaseUpdates} = await load('@codemirror/collab');
    const calls = [];
    const mark = StateEffect.define({map(value, changes) {
        const ranges = [];
        changes.iterChangedRanges((a, b, c, d) => ranges.push([a, b, c, d]), true);
        calls.push([value, changes.length, changes.newLength, ranges,
            changes instanceof ChangeSet ? JSON.stringify(changes.toJSON()) : null]);
        return value;
    }});
    const decode = ([clientID, wire, value]) => ({clientID, changes: ChangeSet.fromJSON(JSON.parse(wire)), effects: [mark.of(value)]});
    const peer = ['peer', '[2,[0,"\\ud800"]]', 'peer'];
    // The first edit splits a surrogate pair. The second edit either has the
    // wrong base length or leaves a terminal zero-width section unmatched.
    const first = ['me', '[1,[0,"X"],1]', 'first'];
    for (const [name, second] of [
        ['wrong base length', '[2,[0,"Y"]]'],
        ['unmatched terminal zero', '[3,[0,"Y"],0]'],
    ]) {
        const submitted = [first, ['me', second, 'second']];
        const pending = submitted.map(decode);
        const history = decode(peer);
        const traces = [false, true].map(described => {
            const over = described ? {...history, changes: history.changes.desc} : history;
            assert.throws(() => rebaseUpdates(pending, [over]), /Mismatched change set lengths/);
            assert.deepEqual(calls.map(call => call[0]), ['first']);
            return {described, calls: calls.splice(0)};
        });
        console.log(JSON.stringify({name, original: ['😀'], peer, submitted, traces}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
