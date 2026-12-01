// Replay with capture_browser_fixture.mjs and the @codemirror/state pin.
import {RangeSet, RangeValue} from '@codemirror/state';

class Point extends RangeValue {
    constructor(id, startSide, endSide) {
        super();
        Object.assign(this, {id, startSide, endSide, point: true});
    }
}

const sets = [
    [
        ['before-side', 0, 2, 0, -1_000_000_001],
        ['at-side', 2, 2, -1_000_000_000, -1_000_000_000],
        ['after-side', 2, 2, -1, -1],
        ['later-position', 3, 3, -1_000_000_001, -1_000_000_001],
    ],
    [
        ['before-side-second-set', 1, 2, 0, -1_000_000_001],
        ['after-side-second-set', 2, 2, 0, 0],
    ],
];
const built = sets.map(ranges => RangeSet.of(ranges.map(([id, from, to, start, end]) =>
    new Point(id, start, end).range(from, to))));

function collect(cursor) {
    const ids = [];
    for (; cursor.value; cursor.next()) ids.push(cursor.value.id);
    return ids;
}

globalThis.nativeSupport = [1, 2, 3].map(from => {
    const to = 4;
    const points = [];
    const open = RangeSet.spans(built, from, to, {
        span() {},
        point(start, end, value, _active, openStart, rank) {
            points.push([start, end, value.id, openStart, rank]);
        },
    });
    return JSON.stringify({
        sets, from, to,
        single: built.map(set => collect(set.iter(from))),
        combined: collect(RangeSet.iter(built, from)),
        points, open,
    });
});
