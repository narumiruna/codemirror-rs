// Replay with capture_browser_fixture.mjs and the @codemirror/state pin.
import {RangeSet, RangeValue} from '@codemirror/state';

class SidedRange extends RangeValue {
    constructor(id, startSide, endSide, point) {
        super();
        Object.assign(this, {id, startSide, endSide, point});
    }
}

function range([id, from, to, startSide, endSide, point]) {
    return new SidedRange(id, startSide, endSide, point).range(from, to);
}

const lowerSide = -1_000_000_000;
const ranges = [
    ['hidden-upper', 0, 0, lowerSide - 3, lowerSide - 1, true],
    ['hidden-lower', 0, 0, lowerSide - 2, lowerSide - 2, true],
    ['on-boundary', 0, 0, lowerSide, lowerSide, true],
    ['negative-at-one', 1, 1, lowerSide - 1, lowerSide - 1, true],
    ['regular', 2, 4, 0, 0, false],
    ['overlap', 3, 5, 0, 0, false],
];
const cases = [
    {id: 'no-op', ranges, add: []},
    {id: 'add-to-top', ranges, add: [['tail', 5, 6, 0, 0, false]]},
    {id: 'spill-into-lower-layer', ranges, add: [['inside-regular', 3, 4, 0, 0, false]]},
    {id: 'keep-filter', ranges, add: [], drop: []},
    {id: 'scoped-filter', ranges, add: [], drop: ['on-boundary'], bounds: [0, 0]},
    {
        id: 'crossed-point-after-seek',
        ranges: [
            ['on-boundary', 0, 0, lowerSide - 1, lowerSide, true],
            ['after-side', 0, 0, lowerSide, 0, true],
            ['crossed-point', 0, 0, 0, lowerSide - 1, true],
        ],
        add: [],
        drop: [],
    },
];

globalThis.nativeSupport = cases.map(test => {
    const source = RangeSet.of(test.ranges.map(range));
    const visited = [];
    const updated = source.update({
        add: test.add.map(range),
        filter: test.drop && ((_from, _to, value) => {
            visited.push(value.id);
            return !test.drop.includes(value.id);
        }),
        filterFrom: test.bounds?.[0],
        filterTo: test.bounds?.[1],
    });
    const visible = [];
    for (const cursor = updated.iter(); cursor.value; cursor.next()) visible.push(cursor.value.id);
    return JSON.stringify({...test, visited, visible, size: updated.size});
});
