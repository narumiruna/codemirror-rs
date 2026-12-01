// Replay: node crates/parity-tests/tests/fixtures/view_line_boundary.mjs ARCHIVES
// Run the unchanged pinned movement with scripted layout and hit testing.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected an archive directory');
const scratch = mkdtempSync(join(tmpdir(), 'cm-line-boundary.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState} = await load('@codemirror/state');
    const {BlockType, Direction, EditorView} = await load('@codemirror/view');
    const source = 'abé😀cd\r\nXYZ\n';
    const state = EditorState.create({doc: source});
    const {byteAt, units} = projectedOffsets(source);
    assert.equal(state.doc.length, units);
    const text = [0, 7, 'text'];
    const mixed = [0, 7, [[0, 3, 'text'], [3, 3, 'widget'], [3, 7, 'text']]];
    const cases = [
        {name: 'no-wrap-at-logical-end', head: 5, includeWrap: false, wrap: true},
        {name: 'no-wrap-at-logical-start', head: 5, includeWrap: false, wrap: true, forward: false},
        {name: 'no-wrapping-configured', head: 5},
        {name: 'widget-even-when-wrapping', block: [2, 5, 'widget'], head: 3, wrap: true},
        {name: 'prefer-text-before-shared-edge', head: 3, assoc: -1, block: mixed, includeWrap: false},
        {name: 'prefer-text-after-shared-edge', head: 3, assoc: 1, block: mixed, includeWrap: false},
        {name: 'missing-association-prefers-before', head: 3, assoc: 0, block: mixed, includeWrap: false},
        {name: 'text-wins-over-earlier-touching-widget', head: 3,
            block: [0, 7, [[0, 3, 'widget'], [3, 7, 'text']]], forward: false},
        {name: 'interior-widget-wins', head: 3, wrap: true,
            block: [0, 7, [[0, 2, 'text'], [2, 5, 'widget'], [5, 7, 'text']]]},
        {name: 'gap-in-composite-falls-back-to-parent', head: 3, wrap: true,
            block: [0, 7, [[0, 2, 'text'], [5, 7, 'text']]]},
        {name: 'ltr-forward-hit', head: 3, wrap: true, hit: [6, -1]},
        {name: 'ltr-backward-hit-uses-preceding-character', head: 3, assoc: -1,
            wrap: true, forward: false, hit: [2, 1]},
        {name: 'rtl-forward-hit', head: 3, wrap: true, rtl: true, hit: [5, -1]},
        {name: 'rtl-backward-on-start-does-not-probe-before-block', head: 3, assoc: -1,
            wrap: true, rtl: true, block: [3, 7, 'text'], forward: false, hit: [3, -1]},
        {name: 'widget-break-enables-wrap-hit', head: 3, block: [0, 7, 'breaks'], hit: [6, 1]},
        {name: 'composite-wrap-hit-uses-chosen-block-direction', head: 3, assoc: 1,
            block: mixed, wrap: true, hit: [5, -1]},
        {name: 'missing-coordinates-fall-back', head: 3, wrap: true, coords: null},
        {name: 'missing-hit-falls-back', head: 3, wrap: true, hit: null},
        {name: 'uses-head-not-anchor-and-clears-metadata', head: 3, anchor: 10,
            block: mixed, wrap: true, hit: [2, -1]},
        {name: 'preceding-crlf-in-joined-block', head: 8, assoc: -1, wrap: true, block: [0, 11, 'text'], hit: [10, 1]},
        {name: 'preceding-supplementary-character', head: 5, assoc: -1, wrap: true, hit: [6, 1]},
    ];
    const rect = ([left, top, right, bottom]) => ({left, top, right, bottom});
    const bounds = [10.5, 3, 150.25, 110];
    const blockAt = ([from, to, kind]) => ({from, to,
        type: Array.isArray(kind) ? kind.map(blockAt) : kind === 'widget' ? BlockType.WidgetRange : BlockType.Text,
        widgetLineBreaks: +(kind === 'breaks'),
    });
    const nativeBlock = ([from, to, kind]) => [byteAt(from), byteAt(to), Array.isArray(kind) ? kind.map(nativeBlock) : kind];
    for (const {name, head, anchor = head, assoc = 1, block = text, forward = true, includeWrap = true,
        rtl = false, wrap = false, coords = [26, 40.25, 26, 61.25], hit = null} of cases) {
        const trace = [];
        const nativeHit = hit && [byteAt(hit[0]), hit[1]];
        const start = EditorSelection.range(anchor, head, 17, 3, assoc);
        const view = {
            lineBlockAt(pos) {trace.push(['block', byteAt(pos)]); return blockAt(block);},
            lineWrapping: wrap,
            coordsAtPos(pos, side = 1) {
                // Moving backwards one editor unit can point inside a surrogate
                // pair. Record the scalar start for the native UTF-8 host.
                const isLow = (state.doc.sliceString(pos, pos + 1).charCodeAt(0) & 0xfc00) === 0xdc00;
                trace.push(['coords', byteAt(pos - Number(isLow)), side]);
                return coords && rect(coords);
            },
            dom: {getBoundingClientRect() {trace.push(['bounds']); return rect(bounds);}},
            textDirectionAt(pos) {trace.push(['direction', byteAt(pos)]); return rtl ? Direction.RTL : Direction.LTR;},
            posAndSideAtCoords({x, y}, precise = true) {
                trace.push(['hit', x, y, precise]);
                return hit && {pos: hit[0], assoc: hit[1]};
            },
        };
        const result = EditorView.prototype.moveToLineBoundary.call(view, start, forward, includeWrap);
        const describe = r => [byteAt(r.anchor), byteAt(r.head), r.assoc, r.goalColumn ?? null, r.bidiLevel ?? null];
        console.log(JSON.stringify({name, source, start: describe(start), block: nativeBlock(block), forward,
            includeWrap, rtl, wrap, coords, bounds, hit: nativeHit, trace, result: describe(result)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
