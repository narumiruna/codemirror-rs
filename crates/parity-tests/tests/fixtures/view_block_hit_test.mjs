// Regenerate: node crates/parity-tests/tests/fixtures/view_block_hit_test.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected an archive directory');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'cm-block-hit-test.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {url} = install('@codemirror/view');
    // Expose the pinned internal scan direction. Stub only inline shaping;
    // block selection, padding skips and offscreen estimation run unchanged.
    const source = readFileSync(new URL(url), 'utf8');
    const seam = 'return new InlineCoordsScan(view, x, y, view.textDirectionAt(block.from)).scanTile(line, block.from);';
    assert.equal(source.split(seam).length, 2);
    const oracle = new URL('./block-hit-test-fixture.mjs', url);
    writeFileSync(oracle, source.replace(seam, 'return view.fixtureInlineHit(block, x, y);') + '\nexport { posAtCoords };\n');
    const {BlockType, posAtCoords} = await import(oracle.href);

    const mixed = 'a😀b\r\nc\n\t\u0301e\u0301😀z\rlast\n';
    const metrics = [10, 40, 100, 10, 16, 2]; // left, doc top, doc height, text height, line height, char width
    const blocks = [
        // from, to, top, bottom, text edges (null for widgets), inline hit
        [0, 4, 0, 18, [4, 14], [3, -1]],
        [5, 6, 18, 34, null],
        [7, 14, 34, 58, [39, 52], [11, 1]],
        [15, 19, 58, 82, [62, 79], [17, 1]],
        [20, 20, 82, 100, [85, 95], [20, 1]],
    ];
    const stored = ['prefix', 'a\r', '😀b', 'tail'];
    const cases = [
        {name: 'padded-document-edges-and-measured-text', probes: [
            ['above', 12, 39], ['at-top', 12, 40], ['below', 12, 141],
            ['at-bottom-precise', 12, 140], ['at-bottom-imprecise', 12, 140, false],
            ['in-viewport-inline', 700, 88, false],
        ]},
        {name: 'widget-half-and-precise-viewport', probes: [
            ['upper-half', 8, 65], ['midpoint', 12, 66], ['lower-half', 12, 70],
        ]},
        {name: 'widget-abutting-viewport', viewport: [0, 5], probes: [
            ['precise-miss', 8, 65], ['imprecise-start', 8, 65, false], ['imprecise-end', 8, 66, false],
        ]},
        {name: 'scan-through-padding-and-widgets', probes: [
            ['down-at-text-bottom', 12, 54, false, 1], ['down-from-bottom-padding', 12, 55, false, 1],
            ['up-at-text-top', 12, 79, false, -1], ['up-from-top-padding', 12, 76, false, -1],
            ['up-out-of-document', 12, 41, false, -1], ['down-out-of-document', 12, 139, false, 1],
        ]},
        {name: 'missing-text-edge-skips-the-block', blocks: blocks.map((block, i) => i ? block : [...block.slice(0, 4), [], block[5]]),
            probes: [['down-past-unmeasured', 12, 50, false, 1]]},
        {name: 'offscreen-column-estimates', viewport: [0, 6], probes: [
            ['precise-miss', 12, 80], ['clamp-left', 5, 80, false], ['tab-and-extending-mark', 10.5, 80, false],
            ['tab-stop', 12, 80, false], ['half-tie-and-combining-text', 12.25, 80, false],
            ['supplementary-cluster', 12.75, 80, false], ['clamp-right', 90, 80, false],
            ['scan-down-strictly-past-viewport', 12, 75, false, 1],
        ]},
        {name: 'custom-tab-size', tabSize: 2, viewport: [0, 6], probes: [
            ['at-tab-stop', 11, 80, false], ['past-tab-stop', 11.5, 80, false],
        ]},
        {name: 'scan-at-viewport-equality-still-checks-raw-edge', viewport: [0, 7], probes: [
            ['imprecise', 12, 79, false, 1], ['precise', 12, 79, true, 1],
        ]},
        {name: 'scan-up-stops-before-viewport', viewport: [15, 20], probes: [
            ['estimate', 12, 95, false, -1], ['precise-miss', 12, 95, true, -1],
        ]},
        {name: 'wrapped-estimate-uses-original-client-y', viewport: [0, 6],
            metrics: [10, 40, 100, 10, 12, 2, 2], probes: [
                ['negative-half-tie', 8.75, 80, false], ['below-negative-half', 8.749999, 80, false],
                ['original-point-after-widget-scan', 8.75, 65, false, 1],
            ]},
        {name: 'fractional-columns-per-wrapped-row', viewport: [0, 6],
            metrics: [10, 40, 100, 10, 12, 2, 5.375], probes: [['next-stop-at-column-5.5', 1.75, 80, false]]},
        {name: 'wrap-height-threshold-is-strict', viewport: [0, 6], metrics: [...metrics, 2],
            probes: [['no-wrap-correction', 12, 80, false]]},
        {name: 'estimated-fold-joined-block-keeps-original-mixed-ending-bytes', viewport: [20, 20],
            blocks: [[0, 19, 0, 100, [4, 96]]], probes: [
                ['after-crlf', 12, 80, false], ['after-lone-cr', 17.5, 80, false], ['end', 100, 80, false],
            ]},
        {name: 'estimated-fold-with-explicit-lf-and-content-cr', stored, separator: '\n', viewport: [0, 6],
            blocks: [[7, 13, 0, 100, [4, 96]]], probes: [
                ['content-cr', 11, 80, false], ['stored-break', 11.5, 80, false], ['after-emoji', 12, 80, false],
            ]},
        {name: 'configured-output-separator-counts-in-utf16', stored, separator: '::', viewport: [0, 6],
            blocks: [[7, 13, 0, 100, [4, 96]]], probes: [
                ['first-separator-unit', 11.5, 80, false], ['inside-emoji', 12, 80, false],
                ['after-emoji-in-output', 12.5, 80, false], ['next-line-start', 100, 80, false],
            ]},
        {name: 'output-separator-can-put-pin-past-document-end', stored, separator: '::', viewport: [0, 6],
            blocks: [[7, 18, 0, 100, [4, 96]]], probes: [['beyond-end', 100, 80, false]]},
        {name: 'empty-document', source: '', viewport: [0, 0], blocks: [[0, 0, 0, 100, [0, 100]]],
            probes: [['above', 12, 39], ['precise', 12, 41], ['estimate', 12, 41, false]]},
    ];

    for (const spec of cases) {
        const {name, stored = null, separator = null, tabSize = null, source = stored ? stored.join('\n') : mixed,
            metrics: sample = metrics, blocks: geometry = blocks, probes} = spec;
        const doc = stored ? Text.of(stored) : source;
        const extensions = [];
        if (separator != null) extensions.push(EditorState.lineSeparator.of(separator));
        if (tabSize != null) extensions.push(EditorState.tabSize.of(tabSize));
        const state = EditorState.create({doc, extensions});
        const byteAt = stored ? storedOffsets(source) : projectedOffsets(source).byteAt;
        const viewport = spec.viewport ?? [0, state.doc.length];
        const [left, docTop, docHeight, textHeight, defaultLineHeight, defaultCharacterWidth, lineLength] = sample;
        const paddingTop = 8;
        const rows = geometry.map(([from, to, top, bottom, edges, inline]) => ({from, to, top, bottom,
            height: bottom - top, length: to - from, type: edges ? BlockType.Text : BlockType.WidgetRange, edges, inline}));
        const steps = [];
        for (const [label, x, y, precise = true, scan = null] of probes) {
            const trace = [];
            let active;
            const view = {
                state, defaultLineHeight, defaultCharacterWidth, lineWrapping: lineLength != null,
                viewport: {from: viewport[0], to: viewport[1]},
                contentDOM: {getBoundingClientRect: () => ({left, top: docTop - paddingTop})},
                viewState: {paddingTop, docHeight, heightOracle: {lineLength, textHeight}},
                elementAtHeight(offset) {
                    trace.push(['block', offset]);
                    active = rows.find(row => row.top <= offset && offset <= row.bottom);
                    assert.ok(active, `${name}: no block at ${offset}`);
                    return active;
                },
                docView: {
                    coordsAt(pos, side) {
                        trace.push(['edge', byteAt(pos), side]);
                        const [top, bottom] = active.edges;
                        return top == null ? null : {top: top + docTop, bottom: bottom + docTop};
                    },
                    lineAt() { return {length: active.length}; },
                },
                fixtureInlineHit(block, x, y) {
                    trace.push(['inline', byteAt(block.from), x, y]);
                    const [pos, assoc] = block.inline;
                    return {pos, assoc};
                },
            };
            const hit = posAtCoords(view, {x, y}, precise, scan);
            const byte = hit && byteAt(hit.pos);
            const result = byte == null ? null : [byte, hit.assoc];
            steps.push({label, point: [x, y], precise, scan, trace, result,
                ...(hit && byte == null ? {unmappableUnit: hit.pos} : {})});
        }
        console.log(JSON.stringify({name, source, stored, separator, tabSize, metrics: sample, viewport: viewport.map(byteAt),
            blocks: rows.map(({from, to, top, bottom, edges, inline}) =>
                [byteAt(from), byteAt(to), top, bottom, edges, inline ? [byteAt(inline[0]), inline[1]] : null]), steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}

// In stored text, a content CR before a line break occupies a separate unit.
function storedOffsets(source) {
    let byte = 0;
    const offsets = [0];
    for (const scalar of source) {
        if (scalar.length === 2) offsets.push(null);
        offsets.push(byte += Buffer.byteLength(scalar));
    }
    return pos => offsets[pos];
}
