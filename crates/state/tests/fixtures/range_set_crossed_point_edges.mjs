// Replay with node range_set_crossed_point_edges.mjs ARCHIVE_ROOT.
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'range-set-crossed-point-edges-'));
try {
    const {ChangeSet, RangeSet, RangeValue} = await pinnedModules(archives, root).load('@codemirror/state');
    class Point extends RangeValue {
        constructor(id, startSide, endSide) {
            super();
            Object.assign(this, {id, startSide, endSide, point: true});
        }
    }

    // All offsets fit both UTF-8 and UTF-16 (e.g. the document "abcd").
    const length = 4;
    const atom = RangeSet.of(new Point('atom', 0, 0).range(0, 2));
    for (const [id, endSides] of [
        ['skip-through-last-crossed-edge', [-1, -1, -1, 1, -1]],
        ['keep-last-forward-edge', [-1, -1, -1, -1, -1, -1, 1, -1, 1]],
        ['keep-early-forward-edge', [-1, 1, -1, 1, 1, 1, 1]],
        ['ordered-edges', [-1, -1, -1, 1, 1]],
    ]) {
        // The empty points fit in one layer. Their start sides are ordered,
        // but a crossed edge can put its end side before an earlier end side.
        const points = RangeSet.of(endSides.map((side, i) => new Point(`p${i}`, 1, side).range(2)));
        const sets = [atom, points];
        const spans = [];
        const open = RangeSet.spans(sets, 0, length, {
            span(from, to, active, open) {
                spans.push(['span', from, to, active.map(v => v.id), open]);
            },
            point(from, to, value, active, open, rank) {
                spans.push(['point', from, to, value.id, active.map(v => v.id), open, rank]);
            },
        });
        const diff = [];
        RangeSet.compare(sets, [], ChangeSet.empty(length), {
            compareRange(from, to, a, b) {
                diff.push(['range', from, to, a.map(v => v.id), b.map(v => v.id)]);
            },
            comparePoint(from, to, a, b) {
                diff.push(['point', from, to, a?.id ?? null, b?.id ?? null]);
            },
            boundChange(pos) {
                diff.push(['bound', pos]);
            },
        });
        console.log(JSON.stringify({id, endSides, length, spans, open, diff}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
