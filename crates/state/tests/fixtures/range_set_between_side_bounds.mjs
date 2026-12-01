// Replay with capture_browser_fixture.mjs and the @codemirror/state pin.
import {RangeSet, RangeValue} from '@codemirror/state';

class SidedRange extends RangeValue {
    constructor(id, startSide, endSide) {
        super();
        Object.assign(this, {id, startSide, endSide});
    }
}

const far = 1_000_000_000;
const cases = [
    ['lower-inclusive', [2, 5], [
        ['below', 0, 2, 0, -far - 1], ['equal', 0, 2, 0, -far],
        ['above', 0, 2, 0, -far + 1], ['inside', 3, 4, 0, 0],
    ]],
    ['upper-exclusive', [0, 2], [
        ['before', 0, 1, 0, 0], ['below', 2, 4, far - 1, 0],
        ['equal', 2, 4, far, 0], ['above', 2, 4, far + 1, 0],
    ]],
    ['extreme-interior-sides', [0, 4], [
        ['inside', 1, 3, far + 1, -far - 1], ['end', 4, 4, 0, 0],
    ]],
    ['zero-width-query', [2, 2], [
        ['lower-outside', 0, 2, 0, -far - 1], ['upper-outside', 2, 4, far, 0],
        ['lower-edge', 0, 2, 0, -far], ['upper-inside', 2, 4, far - 1, 0],
    ]],
    ['crossed-empty-edges', [2, 3], [
        ['earlier', 2, 2, -far - 3, -far + 1], ['crossed', 2, 2, -far + 1, -far - 1],
        ['later', 2, 2, -far + 2, -far + 2],
    ]],
];

globalThis.nativeSupport = cases.map(([id, query, ranges]) => {
    const set = RangeSet.of(ranges.map(([name, from, to, start, end]) =>
        new SidedRange(name, start, end).range(from, to)), true);
    const visit = stop => {
        const visited = [];
        set.between(...query, (from, to, value) => {
            visited.push([value.id, from, to]);
            return !stop;
        });
        return visited;
    };
    return JSON.stringify({id, query, ranges, visited: visit(false), first: visit(true)});
});
