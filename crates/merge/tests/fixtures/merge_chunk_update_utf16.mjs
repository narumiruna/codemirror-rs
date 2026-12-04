// From the repository root, with the offline npm archives:
// node crates/merge/tests/fixtures/merge_chunk_update_utf16.mjs <archive-dir>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const line = (text, repeat = 1) => [Array.from({length: text.length}, (_, i) => text.charCodeAt(i)), repeat];
const text = lines => lines.map(([units, repeat]) => String.fromCharCode(...units).repeat(repeat));
const at = (lines, index, column = 0) => text(lines.slice(0, index)).join('\n').length + 1 + column;
const edit = (from, to, ...insert) => ({from, to, insert: insert.map(s => line(s))});
const pad = [line('😀', 600), line('=', 1200), line('+', 1200), line('-', 1200)];
const longA = [line('AAA!'), pad[0], line('x / 😀 / end'), pad[1], line('MID!'), pad[2],
    line('y / keep'), pad[3], line('EOF A')];
const longB = [line('BBB?'), ...longA.slice(1, 4), line('MID?'), ...longA.slice(5, 8), line('EOF B')];
const x = at(longA, 2), y = at(longA, 6);
// The first window starts between the units of an emoji, not at a scalar or line boundary.
assert.equal(text(longA).join('\n').charCodeAt(x - 1000), 0xde00);

const cases = [
    {name: 'disjoint-then-peer', docs: [longA, longB], seedScan: 2, steps: [
        // Adjacent sections form one changed range; the second edit is a separate window.
        {side: 0, edits: [edit(x, x + 1, 'XX'), edit(x + 1, x + 2, '!'), edit(y, y + 1, '\ud800')]},
        {side: 1, edits: [edit(x + 5, x + 6), edit(y, y, 'new', '')]},
        {side: 0, edits: []},
    ]},
    {name: 'logical-lines-and-virtual-eof', docs: [[line('same\r\nold'), line('😀')],
        [line('same\r'), line('new'), line('😀!')]], seedScan: 500, steps: [
        {side: 1, edits: [edit(8, 9, '!'), edit(13, 13, '\ud800')]},
        {side: 0, edits: [edit(10, 11), edit(12, 12, '', '\udfff')]},
    ]},
    {name: 'virtual-end-anchor', docs: [[line('body old'), line('=', 2200)],
        [line('body old'), line('=', 2201)]], seedScan: 500, steps: [
        // The +1,000 cut is inside the old EOF chunk; its end is virtual.
        {side: 0, edits: [edit(0, 1, '!')]},
    ]},
    {name: 'disjoint-windows-on-one-logical-line', docs: [[line('=\n', 2300)],
        [line('=\n', 2300)]], seedScan: 500, steps: [
        {side: 1, edits: [edit(20, 21, '!'), edit(3000, 3001, '?')], overlaps: true},
    ]},
    {name: 'empty-side', docs: [[line('')], [line('😀')]], seedScan: 500, steps: [
        {side: 1, edits: [edit(0, 1)]},
        {side: 0, edits: [edit(0, 0, '\ude00')]},
        {side: 1, edits: [edit(1, 1, '', '')]},
    ]},
];

const range = ({fromA, toA, fromB, toB}) => [fromA, toA, fromB, toB];
function snapshot(chunks) {
    return chunks.map(chunk => ({range: range(chunk), end: [chunk.endA, chunk.endB],
        changes: chunk.changes.map(range), precise: chunk.precise}));
}
function check(chunks, docs, name) {
    const strings = docs.map(doc => doc.toString());
    let ends = [0, 0];
    for (const chunk of chunks) {
        const [baseA, , baseB] = range(chunk);
        for (const change of chunk.changes) {
            let [a, ae, b, be] = range(change);
            a += baseA; ae += baseA; b += baseB; be += baseB;
            assert.ok(ends[0] <= a && a <= ae && ae <= strings[0].length, name);
            assert.ok(ends[1] <= b && b <= be && be <= strings[1].length, name);
            assert.equal(strings[0].slice(ends[0], a), strings[1].slice(ends[1], b), name);
            ends = [ae, be];
        }
    }
    assert.equal(strings[0].slice(ends[0]), strings[1].slice(ends[1]), name);
}

assert.equal(process.argv.length, 3);
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'merge-chunk-update-utf16.'));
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
    const {ChangeSet, Text} = await load('@codemirror/state');
    for (const {name, docs, seedScan, steps} of cases) {
        const pair = docs.map(lines => Text.of(text(lines)));
        let chunks = Chunk.build(...pair, {scanLimit: seedScan});
        check(chunks, pair, name);
        const seed = snapshot(chunks);
        const updates = steps.map(({side, edits, overlaps = false}) => {
            const changes = ChangeSet.of(edits.map(({from, to, insert}) => ({from, to,
                insert: insert.length ? Text.of(text(insert)) : Text.empty})), pair[side].length);
            pair[side] = changes.apply(pair[side]);
            const config = {scanLimit: 500};
            const next = (side === 0 ? Chunk.updateA : Chunk.updateB)(chunks, ...pair, changes.desc, config);
            check(next, pair, name);
            const reused = next.map(chunk => chunks.findIndex(old => old.changes === chunk.changes));
            chunks = next;
            const warm = snapshot(next);
            const fresh = snapshot(Chunk.build(...pair, config));
            const differsFromFresh = JSON.stringify(warm) !== JSON.stringify(fresh);
            assert.equal(next.some((chunk, i) => i > 0 &&
                (next[i - 1].toA > chunk.fromA || next[i - 1].toB > chunk.fromB)), overlaps, name);
            return {side, edits, warm, reused, differsFromFresh, ...(overlaps ? {fallback: fresh} : {})};
        });
        if (name === 'disjoint-then-peer') {
            for (const update of updates) {
                assert.ok(update.differsFromFresh, name);
                assert.ok(update.reused.filter(index => index >= 0).length >= 3, name);
            }
            assert.ok(updates[0].warm.some((chunk, i) => !chunk.precise && updates[0].reused[i] >= 0), name);
        }
        console.log(JSON.stringify({name, docs, seedScan, seed, updates}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
