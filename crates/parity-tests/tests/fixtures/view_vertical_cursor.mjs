// Regenerate: node crates/parity-tests/tests/fixtures/view_vertical_cursor.mjs <archive-root>
// pinned_modules.mjs verifies the SHA-512 pins for view, state, and all dependencies.
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected an archive directory');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'cm-vertical-cursor.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, RangeSet} = await load('@codemirror/state');
    const {url} = install('@codemirror/view');
    // Replace only the native host seam, not the scan, fallback, or atomic
    // range algorithm. The oracle supplies raw hits instead of DOM layout.
    const seam = 'function posAtCoords(view, coords, precise, scanY) {';
    const source = readFileSync(new URL(url), 'utf8');
    assert.equal(source.split(seam).length, 2);
    const instrumented = new URL('./vertical-cursor-fixture.mjs', url);
    writeFileSync(instrumented, source.replace(seam, `${seam}
    if (view.cursorFixtureHit) return view.cursorFixtureHit(coords, precise, scanY);`));
    const {EditorView, Decoration} = await import(instrumented.href);

    const doc = 'abc😀def\nx\n0123456789\nend\n';
    const caret = (head, assoc = 0, goal = null, level = null) => [head, head, assoc, goal, level];
    const hit = (position, assoc, rect = null) => [position, assoc, rect];
    const end = doc.length;
    const cases = [
        {name: 'short-row-clamps-hit-but-not-goal', moves: [
            {start: caret(6), caret: [92, 108, 120], hits: [hit(10, -1, [48, 125, 140])]},
            {caret: [48, 125, 140], hits: [hit(17, 1, [92, 143, 156])]},
            {forward: false, caret: [92, 143, 156], hits: [hit(10, -1, [48, 125, 140])]},
        ]},
        {name: 'fractional-height-rounded-down-same-row-retry', moves: [
            {start: caret(2), caret: [66, 108, 120], hits: [
                hit(2, 1, [66, 108, 120]), hit(3, -1, [70, 114, 126]), hit(9, 1, [43, 134, 146]),
            ]},
        ]},
        {name: 'explicit-distance-still-retries-in-half-height-steps', moves: [
            {start: caret(5, -1, -3), forward: false, distance: 8.5, caret: [75, 146, 160], hits: [
                hit(5, -1, [75, 146, 160]), hit(3, 1, [69, 115, 130]),
            ]},
        ]},
        {name: 'moved-on-same-offset-at-wrap-affinity', moves: [
            {start: caret(6, -1), caret: [117, 115, 130], hits: [hit(6, 1, [44, 135, 148])]},
        ]},
        {name: 'nonempty-range-head-association', moves: [
            {start: [11, 7, 0, null, 2], caret: [103, 136, 150], hits: [hit(12, -1)]},
            {start: [5, 10, 0, null, 3], forward: false, caret: [49, 136, 150], hits: [hit(2, 1)]},
            {start: {undirectional: [5, 10]}, caret: [49, 136, 150], hits: [hit(12, 1)]},
        ]},
        {name: 'unmeasured-start-estimates-utf16-with-hidden-crlf', doc: 'x😀\r\nyz\nnext', moves: [
            {start: caret(5), block: [0, 10, 25], hits: [hit(7, 1)]},
        ]},
        {name: 'estimated-goal-clamped-to-content-width', width: 100, moves: [
            {start: caret(7), block: [0, 8, 20], hits: [hit(10, -1, [45, 132, 141])]},
        ]},
        {name: 'unmeasured-start-with-retained-goal-uses-block-top', moves: [
            {start: caret(14, 1, 132), forward: false, distance: 13, block: [11, 50, 70], hits: [hit(10, -1)]},
        ]},
        {name: 'strict-bottom-boundary-and-overrun', moves: [
            {start: caret(end - 2), distance: 6, caret: [65, 197, 214], hits: [hit(end, -1, [40, 214, 227])]},
            {start: caret(end - 2, 0, 20), distance: 7, caret: [65, 197, 214], hits: [hit(end, -1)]},
        ]},
        {name: 'top-equality-retries-then-exits', moves: [
            {start: caret(1, 0, 5), forward: false, caret: [47, 106, 120], hits: [hit(1, 1, [47, 106, 120]), hit(0, 1)]},
        ]},
        {name: 'corresponding-edges-need-no-layout', moves: [
            {start: caret(end, -1, 55, 4), hits: []},
            {start: [3, 0, 0, 15, 3], forward: false, hits: []},
            {start: caret(0, 0, 12), forward: false, hits: []},
        ]},
        {name: 'empty-doc', doc: '', moves: [
            {start: caret(0, 1, 2, 1), hits: []},
            {start: caret(0), forward: false, hits: []},
        ]},
        {name: 'overlapping-atoms-repeat-in-later-passes', atoms: [[[12, 17]], [[2, 14]], [[3, 6], [6, 8]]], moves: [
            {start: caret(1), caret: [45, 109, 124], hits: [hit(10, 1)]},
        ]},
        {name: 'atomic-endpoints-are-not-interior', atoms: [[[2, 10], [10, 17]]], moves: [
            {start: caret(1), caret: [44, 110, 125], hits: [hit(10, 1)]},
        ]},
        {name: 'atom-bias-follows-offset-instead-of-scan-direction', atoms: [[[8, 16]], [[5, 10]]], moves: [
            {start: caret(17), caret: [66, 130, 143], hits: [hit(12, -1)]},
            {start: caret(5), forward: false, caret: [53, 130, 143], hits: [hit(12, 1)]},
        ]},
        {name: 'same-offset-atomic-bias-is-forward', atoms: [[[8, 15]]], moves: [
            {start: caret(10, 1), forward: false, caret: [53, 130, 143], hits: [hit(10, -1, [49, 107, 122])]},
        ]},
        {name: 'zero-distance-can-retry', moves: [
            {start: caret(2), distance: 0, caret: [62, 109, 123], hits: [hit(2, 1, [62, 109, 123]), hit(9, 1)]},
        ]},
    ];
    for (const {name, doc: source = doc, atoms = [], width = 8, moves} of cases) {
        const {byteAt, units} = projectedOffsets(source);
        const state = EditorState.create({doc: source, extensions: atoms.map(set => {
            const ranges = RangeSet.of(set.map(([from, to]) => Decoration.mark({}).range(from, to)), true);
            return EditorView.atomicRanges.of(() => ranges);
        })});
        assert.equal(state.doc.length, units);
        const describe = range => [byteAt(range.anchor), byteAt(range.head), range.assoc, range.goalColumn ?? null,
            range.bidiLevel ?? null, range.undirectional];
        const steps = [];
        let cursor;
        for (const spec of moves) {
            const {start, forward = true, distance = null, hits} = spec;
            const trace = [];
            let hitIndex = 0, initialRead = false;
            const rect = ([left, top, bottom, right = left]) => ({left, top, bottom, right});
            const traceRect = r => [r.left, r.top, r.right, r.bottom];
            const docTop = 105;
            const view = Object.assign(Object.create(EditorView.prototype), {
                viewState: {state, heightOracle: {get textHeight() {trace.push(['height', 13.9]); return 13.9;}},
                    lineBlockAt(pos) {
                        const [from, top, bottom] = spec.block;
                        trace.push(['block', byteAt(pos), [byteAt(from), top + docTop, bottom + docTop]]);
                        return {from, top, bottom};
                    }},
                contentDOM: {getBoundingClientRect() {
                    const bounds = rect([40, 100, 220, 140]);
                    trace.push(['bounds', traceRect(bounds)]);
                    return bounds;
                }},
                coordsAtPos(pos, side) {
                    const sample = initialRead ? hits[hitIndex - 1][2] : spec.caret;
                    initialRead = true;
                    const result = sample ? rect(sample) : null;
                    trace.push(['coords', byteAt(pos), side, result && traceRect(result)]);
                    return result;
                },
                cursorFixtureHit({x, y}, precise, scan) {
                    const [pos, assoc] = hits[hitIndex++];
                    trace.push(['hit', x, y, precise, scan, [byteAt(pos), assoc]]);
                    return {pos, assoc};
                },
            });
            Object.defineProperties(view, {
                documentTop: {value: docTop},
                defaultCharacterWidth: {get() {trace.push(['width', width]); return width;}},
            });
            if (Array.isArray(start)) {
                const [anchor, head, assoc, goal, level] = start;
                cursor = EditorSelection.range(anchor, head, goal, level, assoc);
            } else if (start) {
                cursor = EditorSelection.undirectionalRange(...start.undirectional);
            }
            const initial = start && describe(cursor);
            cursor = view.moveVertically(cursor, forward, distance);
            assert.equal(hitIndex, hits.length, name);
            steps.push({start: initial ?? null, forward, distance, trace, cursor: describe(cursor)});
        }
        console.log(JSON.stringify({name, source, atoms: atoms.flat().map(([a, b]) => [byteAt(a), byteAt(b)]), steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
