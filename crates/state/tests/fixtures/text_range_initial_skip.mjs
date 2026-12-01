// Replay with node text_range_initial_skip.mjs ARCHIVE_ROOT. Both archives must be local.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'text-range-initial-skip-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {EditorState} = await load('@codemirror/state');
    const mixed = 'aéBC\r\nD💡EF\nHI';
    const crlf = 'a💡bc\r\n\r\néxy\r\nz\r\n';

    // Bounds and upstream skips count UTF-16 units and one unit per CRLF.
    // Skip pairs give original bytes first. Pass the original endings explicitly
    // where a document mixes LF and CRLF.
    for (const [id, source, bounds, skips, breaks = []] of [
        ['forward-negative', 'abcde', [1, 4], [[-1, -1], [0, 0], [-1, -1]]],
        ['forward-negative-magnitude', 'abcde', [1, 4], [[-100, -100], [0, 0]]],
        ['forward-negative-clipped', 'abcde', [3, 4], [[-1, -1], [0, 0]]],
        ['forward-negative-doc-start', 'abcde', [0, 4], [[-1, -1], [0, 0]]],
        ['forward-negative-empty', 'abcde', [2, 2], [[-1, -1], [0, 0]]],
        ['forward-negative-supplementary-prefix', '💡abézz', [2, 6], [[-1, -1], [0, 0]]],
        ['forward-negative-to-crlf', mixed, [2, 8], [[-1, -1], [0, 0], [0, 0]], ['\r\n']],
        ['forward-negative-past-crlf', 'a\r\n💡bc', [2, 6], [[-1, -1], [0, 0]]],
        ['forward-negative-crlf-at-leaf-boundary', `${'x'.repeat(1023)}\r\nyz`,
            [512, 1026], [[-1, -1], [0, 0]]],
        ['reverse-positive', 'abcde', [4, 1], [[1, 1], [0, 0], [-1, -1]]],
        ['reverse-positive-at-eof', 'abcde', [5, 1], [[100, 100], [0, 0]]],
        ['reverse-positive-to-crlf', crlf, [5, 1], [[100, 100], [0, 0], [0, 0]], ['\r\n']],
        ['reverse-positive-then-skip', 'ab\r\ncd\nef\r\ngh', [4, 1],
            [[1, 1], [1, 1], [0, 0], [0, 0], [0, 0], [0, 0]], ['\r\n', '\r\n']],
        // Once inside the range, a positive skip is capped by the distance
        // from the current position to the range's upper bound.
        ['reverse-positive-capped-after-entry', 'xyz\nf\nppp', [7, 3],
            [[0, 0], [2, 2], [0, 0], [0, 0]], ['\n']],
        ['reverse-positive-capped-across-crlf', 'a\r\nb\r\ncéz', [6, 1],
            [[0, 0], [4, 4], [0, 0], [0, 0]], ['\r\n']],
        ['reverse-positive-below-cap', 'wxyz\nabc\nqq', [8, 1],
            [[0, 0], [2, 2], [0, 0]], []],
        ['reverse-negative', mixed, [5, 2], [[-5, -3], [0, 0], [0, 0], [0, 0]], ['\r\n']],
    ]) {
        const doc = EditorState.create({doc: source}).doc;
        const {units, byteAt} = projectedOffsets(source);
        assert.equal(doc.length, units);
        const cursor = doc.iterRange(...bounds);
        const [from, to] = bounds.map(byteAt);
        const initial = [cursor.value, cursor.lineBreak, cursor.done];
        const steps = skips.map(([bytes, units]) => {
            const {value, lineBreak, done} = cursor.next(units);
            assert.ok(value.isWellFormed(), id);
            if (lineBreak) assert.equal(value, '\n', id);
            return [bytes, lineBreak ? breaks.shift() : value, lineBreak, done];
        });
        assert.ok(steps.every(([, value]) => typeof value === 'string'), id);
        assert.equal(breaks.length, 0, id);
        console.log(JSON.stringify({id, source, from, to, initial,
            upstreamSkips: skips.map(([, units]) => units), steps}));
    }

    // The target can lack an original byte boundary even if both bounds map.
    // Record UTF-16 units rather than replacing an unpaired surrogate with U+FFFD.
    for (const [id, source, bounds, skip, target] of [
        ['forward-negative-splits-scalar', 'a💡bc', [1, 4], -1, 2],
        ['reverse-negative-splits-scalar', mixed, [5, 2], -2, 7],
    ]) {
        const doc = EditorState.create({doc: source}).doc;
        const {byteAt} = projectedOffsets(source);
        const [from, to] = bounds.map(byteAt);
        assert.throws(() => byteAt(target), /expected an original UTF-8 boundary/);
        const {value, lineBreak, done} = doc.iterRange(...bounds).next(skip);
        assert.equal(value.isWellFormed(), false);
        console.log(JSON.stringify({id, source, from, to, unsupported: 'surrogate',
            upstreamSkip: skip, upstreamTarget: target,
            result: [value.split('').map(unit => unit.charCodeAt(0)), lineBreak, done]}));
    }

    const doc = EditorState.create({doc: 'abcde'}).doc;
    const from = 4, to = 1, upstreamSkip = -100;
    // The raw cursor reads at EOF. The range cursor applies a different
    // logical skip, whose target has no offset in the source.
    const upstreamTarget = from - Math.max(upstreamSkip, to - doc.length);
    assert.ok(upstreamTarget > doc.length);
    const {value, lineBreak, done} = doc.iterRange(from, to).next(upstreamSkip);
    console.log(JSON.stringify({id: 'reverse-negative-beyond-eof', source: 'abcde', from, to,
        unsupported: 'beyond-eof', upstreamSkip, upstreamTarget, result: [value, lineBreak, done]}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
