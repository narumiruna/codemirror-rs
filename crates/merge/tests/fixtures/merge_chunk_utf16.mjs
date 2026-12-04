// From the repository root:
// node crates/merge/tests/fixtures/merge_chunk_utf16.mjs <archive-dir>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const cases = [
    {name: 'equal-empty', a: [''], b: ['']},
    {name: 'equal-flattened-not-equal-lines', a: ['\ud800\r\n😀'], b: ['\ud800\r', '😀']},
    {name: 'literal-lf', a: ['same\nold', 'tail'], b: ['same\nnew', 'tail']},
    {name: 'stored-lf', a: ['same', 'old', 'tail'], b: ['same', 'new', 'tail']},
    {name: 'literal-crlf-vs-stored', a: ['same\r\nold', 'tail'], b: ['same\r', 'new', 'tail']},
    {name: 'mixed-output-separators', a: ['first', 'old', 'last'], b: ['other', 'new', 'last'], separators: ['\r\n', '::']},
    {name: 'lone-high-in-pair', a: ['title', '\ud83d'], b: ['title', '😀']},
    {name: 'lone-low-in-pair', a: ['title', '\ude00'], b: ['title', '😀']},
    {name: 'lone-vs-replacement', a: ['\ud800.\udfff'], b: ['�.�']},
    {name: 'whole-file-insert', a: [''], b: ['😀']},
    {name: 'start-line-insert', a: ['end'], b: ['😀', 'end']},
    {name: 'end-inline-insert', a: ['😀'], b: ['😀!']},
    {name: 'end-line-insert', a: ['😀', ''], b: ['😀', 'last', '']},
    {name: 'end-newline-insert', a: ['😀'], b: ['😀', '']},
    {name: 'extra-blank-line', a: ['same', 'end'], b: ['same', '', 'end']},
    {name: 'terminal-empty-vs-content', a: ['x', ''], b: ['yy']},
    {name: 'unchanged-nonempty-line-gap', a: ['old ----', '!!!', 'old'], b: ['new ----', '!!!', 'new']},
    {name: 'near-on-one-side', a: ['old ----\n!!!', 'old'], b: ['new ----', '!!!', 'new']},
    {name: 'one-blank-line-gap', a: ['old ----', '', 'old'], b: ['new ----', '', 'new']},
    {name: 'two-blank-line-gap', a: ['old ----', '', '', 'old'], b: ['new ----', '', '', 'new']},
    {name: 'stock-shared-break', a: ['🚲 a', 'b', '🚲 a'], b: ['🚲 a', 'a', '🚲 a', 'b', 'é', 'é', '🚲 a']},
    {name: 'stock-empty-at-shared-break', a: ['一baéaBb! 0ába0', '😀', '', '.0😀é1.', '😀ba a'],
        b: ['一baaB1á一áa0', '😀', '', '.0', '', '1! ', 'a']},
    {name: 'stock-coarse', a: ['A\ud800Z'], b: ['B\udfffY'], scanLimit: 2},
    {name: 'checked-shared-break', a: ['same ----', 'old / keep'], b: ['same ----', 'new / keep'],
        override: [[9, 13, 9, 13]]},
    {name: 'checked-interior-shared-break', a: ['X ----', 'old / keep'], b: ['Y ----', 'new / keep'],
        override: [[0, 1, 0, 1], [6, 10, 6, 10]]},
    {name: 'checked-empty-at-shared-break', a: ['same 😀', '', 'prefix old', 'end'], b: ['same 😀', '', 'prefix new', 'end'],
        override: [[8, 8, 8, 8], [16, 19, 16, 19]]},
    {name: 'checked-empty-only', a: ['p', '', 'q'], b: ['p', '', 'q'], override: [[2, 2, 2, 2]]},
    // The first chunk's unadjusted end is 2, not 3. A next start at 4
    // stays separate; clamping early would group the two changes.
    {name: 'checked-empty-clamp-after-grouping', a: ['p', '', '', '.X'], b: ['p', '', '', '.Y'],
        override: [[2, 2, 2, 2], [5, 6, 5, 6]]},
    {name: 'checked-insert-at-shared-break', a: ['p', 'end'], b: ['p', '', 'end'],
        override: [[1, 1, 1, 2]]},
];

const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const lines = doc => doc.toJSON().map(units);
const range = ({fromA, toA, fromB, toB}) => [fromA, toA, fromB, toB];

function checkDiff(a, b, changes, name) {
    let endA = 0, endB = 0;
    for (const [fromA, toA, fromB, toB] of changes) {
        assert.ok(endA <= fromA && fromA <= toA && toA <= a.length, name);
        assert.ok(endB <= fromB && fromB <= toB && toB <= b.length, name);
        assert.equal(a.slice(endA, fromA), b.slice(endB, fromB), name);
        [endA, endB] = [toA, toB];
    }
    assert.equal(a.slice(endA), b.slice(endB), name);
}

assert.equal(process.argv.length, 3);
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'merge-chunk-utf16.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Require local archives for the pinned dependency closure. The shared
    // loader checks SHA-512 before extraction.
    for (const name of ['@codemirror/merge', '@codemirror/language', '@codemirror/state',
        '@codemirror/streamparser', '@codemirror/view', '@lezer/common', '@lezer/highlight',
        '@lezer/lr', '@marijn/find-cluster-break', 'crelt', 'style-mod', 'w3c-keyname']) {
        const pin = pins.get(name);
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pin.version}.tgz`);
        assert.ok(existsSync(file), `missing offline archive: ${file}`);
    }
    const {Change, Chunk, MergeView, presentableDiff} = await load('@codemirror/merge');
    const {EditorState, Text} = await load('@codemirror/state');
    function capture({name, a, b, scanLimit = 500, override, separators = ['', '']}) {
        const docs = [a, b].map(input => Text.of(input));
        const states = docs.map((doc, i) => EditorState.create({doc, extensions: separators[i]
            ? EditorState.lineSeparator.of(separators[i]) : []}));
        const strings = docs.map(doc => doc.toString());
        // Reset the pin's last-diff precision before a custom override.
        if (override) presentableDiff('', '');
        const config = override ? {override: () => override.map(r => new Change(...r))} : {scanLimit};
        const chunks = Chunk.build(...docs, config);
        const changes = presentableDiff(...strings, config).map(range);
        checkDiff(...strings, changes, name);
        const snapshot = chunks.map(chunk => ({
            range: range(chunk),
            end: [chunk.endA, chunk.endB],
            changes: chunk.changes.map(range),
            precise: chunk.precise,
        }));
        assert.deepEqual(snapshot.flatMap(({range: [fromA, , fromB], changes}) =>
            changes.map(([a, b, c, d]) => [a + fromA, b + fromA, c + fromB, d + fromB])), changes, name);
        const plans = chunks.map((chunk, i) => states.map((state, dest) => {
            // Invoke the stock handler with only its dispatch inputs. No DOM
            // or view is created. Parse the insertion through pinned State.
            let plan;
            const revertDOM = {};
            const views = states.map(state => ({state, dispatch({changes: {from, to, insert}, userEvent}) {
                assert.equal(userEvent, 'revert', name);
                const spec = {from, to, insert};
                plan = {range: [from, to], insert: lines(state.toText(insert)),
                    result: lines(state.changes(spec).apply(state.doc))};
            }}));
            MergeView.prototype.revertClicked.call({revertDOM, chunks, revertToA: dest === 0,
                a: views[0], b: views[1]}, {
                target: {parentNode: revertDOM, dataset: {chunk: i}}, preventDefault() {},
            });
            assert.ok(plan && plan.range[1] <= state.doc.length, name);
            return plan;
        }));
        console.log(JSON.stringify({name, docs: docs.map(lines), separators: separators.map(units),
            scanLimit, override: !!override, changes, snapshot, plans}));
    }
    for (const entry of cases) {
        capture(entry);
        if (!entry.override && entry.a.join('\n') !== entry.b.join('\n')) {
            capture({...entry, name: `${entry.name}-reverse`, a: entry.b, b: entry.a,
                separators: entry.separators?.slice().reverse()});
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
