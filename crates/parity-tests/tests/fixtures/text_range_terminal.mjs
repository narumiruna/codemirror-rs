// Replay with node text_range_terminal.mjs ARCHIVE_ROOT. Both archives must be local.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'text-range-terminal-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {EditorState} = await load('@codemirror/state');
    const source = 'a💡bc\r\n\r\néxy\r\nz\r\n';
    const doc = EditorState.create({doc: source}).doc;
    const {units, byteAt} = projectedOffsets(source);
    assert.equal(doc.length, units);

    // Bounds count UTF-16 units and one unit per CRLF. Skip pairs give native
    // bytes first, then UTF-16 units. All returned breaks are CRLF in the source.
    for (const [id, bounds, skips] of [
        ['forward-clipped', [1, 3], [[0, 0], [-4, -2], [0, 0], [-4, -2]]],
        ['reverse-clipped', [5, 3], [[0, 0], [-2, -2], [0, 0], [-2, -2]]],
        ['forward-rewind-before-terminal-break', [1, 6], [[0, 0], [-6, -4], [0, 0], [-2, -1]]],
        ['reverse-terminal-break', [8, 6], [[0, 0], [0, 0], [-2, -1]]],
        ['forward-skip-past-end', [1, 6], [[100, 100], [-8, -5], [0, 0]]],
        ['whole-range-at-eof', [0, units], [[18, 12], [-3, -2], [0, 0]]],
        ['raw-at-eof', null, [[18, 12], [0, 0], [-3, -2], [0, 0], [0, 0]]],
    ]) {
        const cursor = bounds ? doc.iterRange(...bounds) : doc.iter();
        const [from, to] = (bounds ?? [0, units]).map(byteAt);
        const initial = [cursor.value, cursor.lineBreak, cursor.done];
        const steps = skips.map(([bytes, units]) => {
            const {value, lineBreak, done} = cursor.next(units);
            assert.ok(value.isWellFormed(), id);
            if (lineBreak) assert.equal(value, '\n', id);
            return [bytes, lineBreak ? '\r\n' : value, lineBreak, done];
        });
        console.log(JSON.stringify({id, source, raw: !bounds, from, to,
            upstreamSkips: skips.map(([, units]) => units), initial, steps}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
