// node crates/parity-tests/tests/fixtures/range_set_initial_point_open.mjs <archive-root>
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'range-set-initial-point-open-')));
try {
    const {RangeSet, RangeValue} = await pinnedModules(resolve(process.argv[2]), root).load('@codemirror/state');
    class Value extends RangeValue {
        constructor(name, startSide, endSide, point) {
            super();
            Object.assign(this, {name, startSide, endSide, point});
        }
    }
    // Use ASCII positions so UTF-16 units and native UTF-8 bytes agree.
    const mark = (from, to, name, start = 1, end = -1) => [from, to, name, start, end, false];
    const point = (start = 0) => [2, 5, 'point', start, 1, true];
    const oldCover = mark(0, 8, 'old cover');
    const freshCover = mark(2, 8, 'fresh cover', -2);
    const oldShort = mark(0, 3, 'old short');
    const freshShort = mark(2, 3, 'fresh short', -2);
    const losesOpen = [[point()], [freshCover], [oldShort]];
    const gainsOpen = [[oldCover, point()], [freshShort]];
    const cases = [
        ['old short mark counts before pruning', losesOpen, 2, 8],
        ['fresh short mark limits count before pruning', gainsOpen, 2, 8],
        ['point clipped at query end', losesOpen, 2, 4],
        ['point clipped at query start', gainsOpen, 3, 8],
        ['zero-width query at point start', losesOpen, 2, 2],
        ['empty point prunes a mark at the same offset',
            [[[2, 2, 'empty point', 0, 2, true]], [freshCover], [mark(0, 2, 'ending mark', 1, 1)]], 2, 8],
        ['later point uses the preceding span count', gainsOpen, 1, 8],
        ['negative start side uses all covering marks', [[oldCover, point(-1)], [freshShort]], 2, 8],
        ['equal end offset with earlier end side is pruned', [[point()], [freshCover], [mark(0, 5, 'early end')]], 2, 8],
        ['equal end offset and side still cover the point', [[point()], [freshCover], [mark(0, 5, 'same end', 1, 1)]], 2, 8],
        ['lower rank affects initial count but does not cover the point', [[oldShort], [point()], [freshCover]], 2, 8],
    ];
    const names = values => values.map(value => value.name);
    for (const [name, sets, from, to] of cases) {
        const ranges = sets.map(set => RangeSet.of(set.map(([a, b, ...value]) => new Value(...value).range(a, b))));
        const events = [];
        const open = RangeSet.spans(ranges, from, to, {
            span(a, b, active, start) { events.push(['span', a, b, names(active), start]); },
            point(a, b, value, active, start, rank) { events.push(['point', a, b, value.name, names(active), start, rank]); },
        });
        console.log(JSON.stringify([name, sets, from, to, {events, open}]));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
