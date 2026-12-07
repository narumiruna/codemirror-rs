// node raw_numbers.mjs <archive-root>. Only the pinned package computes results.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {runInNewContext} from 'node:vm';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'merge-numbers-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline:true});
    const {Change, Chunk, diff, presentableDiff} = await load('@codemirror/merge');
    const {ChangeDesc, Text} = await load('@codemirror/state');
    const bounds = c => [c.fromA, c.toA, c.fromB, c.toB];
    const pack = c => [bounds(c), c.endA, c.endB, c.precise, c.changes.map(bounds)];
    const tag = (_, v) => typeof v !== 'number' ? v : Object.is(v, -0) ? '-0' : Number.isFinite(v) ? v : String(v);
    const emit = row => console.log(JSON.stringify(row, tag));
    for (const [coords, offsets] of [
        [[-0, 0.25, -1.5, 4.5], [-0, NaN]], [[NaN, 9, 0.25, -Infinity], [NaN, 1]],
        [[Infinity, Infinity, -Infinity, 2], [-Infinity, Infinity]], [[-0, 1, -0, -1], [0.5]],
        [[2 ** 53, 3.25, -2.75, 5], [1, -0.25]],
    ]) {
        const change = new Change(...coords), chunk = new Chunk([change], ...coords);
        const shifted = chunk.offset(offsets[0], offsets.at(-1));
        emit({op:'offset', coords, offsets, result:[bounds(change), bounds(change.offset(...offsets)), pack(chunk), pack(shifted), shifted === chunk, shifted.changes === chunk.changes]});
    }
    // A vm timeout is a harness outcome, not an exception thrown by Merge.
    function probe(name, op, a, b, changes, more = {}) {
        const input = {name, op, a, b, changes, ...more};
        const calls = [];
        const sample = s => [s.length, s.slice(0, 4), s.slice(-4)];
        const config = changes && {override(x, y) {
            calls.push([sample(x), sample(y)]);
            return changes.map(c => new Change(...c));
        }};
        const doc = s => Text.of(s.split('\n'));
        a = a.repeat(more.repeat ?? 1); b = b.repeat(more.repeat ?? 1);
        let result;
        function run() {
            if (op === 'diff' || op === 'present') return (op === 'diff' ? diff : presentableDiff)(a, b, config).map(bounds);
            if (op === 'build') return Chunk.build(doc(a), doc(b), config).map(pack);
            const old = more.old.map(c => new Chunk([new Change(-0, NaN, -Infinity, 0.25)], ...c, false));
            const next = Chunk[op](old, doc(a), doc(b), ChangeDesc.fromJSON(more.desc), config);
            return [next === old, next.map(c => [pack(c), old.indexOf(c), old.findIndex(p => p.changes === c.changes)])];
        }
        try { result = runInNewContext('run()', {run}, {timeout:500}); }
        catch (e) { result = e.code === 'ERR_SCRIPT_EXECUTION_TIMEOUT' ? 'ScanTimeout' : e.name; }
        emit({...input, result, calls});
    }
    for (const [name, a, b, changes] of [
        ['builtin', 'abc def', 'abc red', null], ['equal-override', 'x', 'x', [[-0, 0.75, 0.5, -0]]],
        ['word', 'some word', 'some term', [[5.5, 6.25, 5.5, 6.25]]],
        ['surrogate', 'a𐐀d', 'b𐐀e', [[1.5, 2.5, 1.5, 2.5]]],
        ['line', 'a\n\nb', 'c\n\nd', [[1.25, 2, 1.25, 2], [3.5, 4, 3.5, 4]]],
        ['newline-slide', '  ', 'z\nx\nz\n', [[0.25, 0.25, 0.5, 4.5]]],
        ['fractional-limit', 'ab cd ef gh', 'xy zw pq rs', [[1, 1.5, 1, 1.5], [4.25, 4.5, 4.25, 4.5]]],
        ['two-chunks', 'ab\ncd\nef\ngh\nij', 'ab\ncd\nef\ngh\nij', [[1.25, 1.5, 1.25, 1.5], [12.5, 13, 12.5, 13]]],
        ['reversed', 'abc', 'xyz', [[2.5, 1.25, 2.25, 1]]],
        ['negative', 'abc', 'xyz', [[-1.5, -0.25, 1, 2]]],
        ['outside', 'abc', 'xyz', [[3.25, 4, 2, 2.5]]],
        ['nan-start', 'abc', 'xyz', [[NaN, 1, 0.25, 1.25]]],
        ['nan-end', 'abc', 'xyz', [[0.25, NaN, 0.25, 1.25]]],
        ['infinite', 'abc', 'xyz', [[-Infinity, Infinity, 0, 2]]],
        ['infinite-end', 'abc', 'xyz', [[1.5, Infinity, 1, 2]]],
        ['huge', 'abc', 'xyz', [[2 ** 55, 2 ** 55, NaN, NaN]]],
        ['unreachable-stop', ' ', 'abcd', [[0, 0, 0.25, 3.75]]],
        ['stalled-step', ' ', 'x', [[0, 0, 2 ** 53, 2 ** 53 + 8]]],
        ['negative-scan', ' ', 'a\nb\nc', [[0, 0, -99.5, 4.5]]],
    ]) for (const op of ['diff', 'present', 'build']) probe(name, op, a, b, changes);

    for (const op of ['updateA', 'updateB']) {
        const old = [[-1, NaN, -1, -0], [1001.5, 1003.5, 1001.5, 1003.5], [Infinity, Infinity, 2100.25, Infinity]];
        // The second chunk sets a fractional end for the search window. The
        // first survives because neither end compares greater than its start.
        probe('window', op, 'ab\n', 'cd\n', [[0.25, 0.5, 0.25, 0.5]], {repeat:800, old, desc:[2,-1, 0,1, 2398,-1]});
        probe('window-start', op, 'ab\n', 'cd\n', [[0.25, 0.5, 0.25, 0.5]], {repeat:800, old, desc:[2002,-1, 1,1, 397,-1]});
        probe('nan-delta', op, 'a', 'b', [], {old, desc:[0,NaN, 1,-1]});
        probe('infinite-delta', op, 'a', 'b', [], {old, desc:[0,Infinity, 1,-1]});
        probe('empty', op, 'a', 'b', [], {old, desc:[1,-1]});
        probe('fractional-delta', op, 'abcd', 'wxyz', [[1.5, 2, 1.5, 2]], {old, desc:[1,-1, 0,0.5, 3,-1]});
        probe('bad-override', op, 'a', 'b', [[NaN, 0, 0, 0]], {old:[], desc:[1,1]});
        probe('nan-consumed', op, 'a', 'b', [], {old:[[NaN, 2, Infinity, 3]], desc:[1,1]});
    }
} finally { rmSync(scratch, {recursive:true, force:true}); }
