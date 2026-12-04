// node crates/merge/tests/fixtures/merge_pane_paint_utf16.mjs <offline archive root>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const units = s => s.split('').map(unit => unit.charCodeAt(0));
const lineUnits = doc => doc.toJSON().map(units);
const changes = set => {
    const rows = [];
    set.iterChanges((from, to, _a, _b, insert) => rows.push([from, to, lineUnits(insert)]), true);
    return rows;
};
function* ranges(set) {
    for (const it = set.iter(); it.value; it.next()) yield [it.from, it.to, it.value];
}
const cases = [
    {name: 'multiline marks and live edits on both sides', docs: [
        ['head 😀', 'cat 🦀\r\none', '', 'cat \ud800 grows', 'keep separator', 'stay fixed', 'tail dog'],
        ['head 😀', 'fox 🐈\r\none', '', 'fox \udc00 grows', 'keep separator', 'stay fixed', 'tail pig', ''],
    ], collapse: true, edits: [
        [0, 2, 5, 6, ['\udfff!'], 'input'], // Replace just the low surrogate and shift later offsets.
        [1, 2, 0, 3, ['proposal'], 'rewrite'],
        [0, 7, 0, 0, ['blocked'], 'blocked'],
    ]},
    {name: 'an empty chunk side in each pane', docs: [
        ['head 😀', 'deleted', 'bridge 1', 'bridge 2', 'tail'],
        ['head 😀', 'bridge 1', 'bridge 2', 'inserted', 'tail'],
    ]},
    {name: 'only A has a changed final blank line until an accepted edit', docs: [['head', ''], ['head', 'fox']],
        edits: [[0, 2, 0, 0, ['fox'], 'input']]},
    {name: 'a relative change can start before the block at a shared break', docs: [
        ['🚲 a', 'b', '🚲 a'], ['🚲 a', 'a', '🚲 a', 'b', 'é', 'é', '🚲 a'],
    ]},
    {name: 'empty A cannot see its zero-width viewport at the chunk start', docs: [[''], ['🦀']]},
    {name: 'literal line units are not stored breaks', docs: [['head', 'X\r\nY'], ['head', 'P\r\nQ']]},
    {name: 'no changes', docs: [['same 😀', ''], ['same 😀', '']]},
];

assert.equal(process.argv.length, 3, 'provide local npm archives');
const root = mkdtempSync(join(tmpdir(), 'merge-pane-paint.'));
try {
    const {install, load, pins, installed} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const name = '@codemirror/merge';
    assert.equal(pins.get(name).version, '6.13.0');
    // Export the actual plugin and facets from the verified modules. Do not
    // replace their implementations, and do not construct a DOM or measure it.
    appendFileSync(install(name).url, '\nexport {ChunkField, mergeConfig, decorateChunks, changeGutter, collapseUnchanged, CollapsedRanges};\n');
    appendFileSync(install('@codemirror/view').url, '\nexport {activeGutters};\n');
    const {MergeView, Chunk, ChunkField, mergeConfig, decorateChunks, changeGutter,
        collapseUnchanged, CollapsedRanges} = await load(name);
    const {activeGutters} = await load('@codemirror/view');
    const {Compartment, EditorState, StateEffect, Text} = await load('@codemirror/state');
    const diffConf = {scanLimit: 500}; // The pinned MergeView default, with no timeout.
    console.log(JSON.stringify({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })}));
    for (const {name, docs, collapse = false, edits = []} of cases) {
        const text = docs.map(lines => Text.of(lines));
        const pair = Object.assign(Object.create(MergeView.prototype), {
            diffConf, chunks: Chunk.build(...text, diffConf), scheduleMeasure() {},
        });
        const panes = text.map((doc, i) => {
            const config = new Compartment();
            const extension = (highlightChanges, markGutter) => [
                mergeConfig.of({side: i === 0 ? 'a' : 'b', highlightChanges, markGutter}),
                markGutter ? changeGutter : [],
            ];
            let state = EditorState.create({doc, extensions: [config.of(extension(true, true)),
                EditorState.changeFilter.of(tr => !tr.isUserEvent('blocked')),
                EditorState.transactionFilter.of(tr => tr.isUserEvent('rewrite')
                    ? {changes: {from: 6, to: 7, insert: '!'}, userEvent: 'rewrite'} : tr),
            ]});
            state = state.update({effects: StateEffect.appendConfig.of([
                ChunkField.init(() => pair.chunks), collapse ? collapseUnchanged({margin: 0, minSize: 1}) : [],
            ])}).state;
            if (collapse) assert(state.field(CollapsedRanges).size > 0);
            return {state, config, extension, update(trs) { this.state = trs.at(-1).state; }};
        });
        [pair.a, pair.b] = panes;

        function collect(pane, [from, to], flags) {
            const state = pane.state.update({effects: pane.config.reconfigure(pane.extension(...flags))}).state;
            const view = {state, viewport: {from, to}, plugin: key => {
                assert.equal(key, decorateChunks);
                return plugin;
            }};
            const plugin = decorateChunks.create(view);
            const paint = {blocks: [], lines: [], text: [], gutter: []};
            for (const [a, b, value] of ranges(plugin.deco)) {
                const {class: cls, tagName} = value.spec;
                assert(!value.spec.widget, 'panes have no deletion widget paint');
                if (cls === 'cm-changedLine') paint.lines.push(a);
                else if (cls === 'cm-changedText') paint.text.push([a, b]);
                else paint.blocks.push([a, b, tagName, cls]);
            }
            for (const gutter of state.facet(activeGutters)) {
                assert.equal(gutter.class, 'cm-changeGutter');
                for (const [a, b, marker] of ranges(gutter.markers(view))) {
                    assert.equal(a, b);
                    assert.equal(marker.toDOM, undefined); // Class only, no sign glyph.
                    paint.gutter.push([a, marker.elementClass]);
                }
                if (collapse) for (const [, , value] of ranges(state.field(CollapsedRanges))) {
                    assert.equal(value.spec.widget.type, 'collapsed-unchanged-code');
                    assert.equal(gutter.widgetMarker(view, value.spec.widget), null);
                }
            }
            return paint;
        }

        function frame() {
            const chunks = pair.chunks.map(ch => [[ch.fromA, ch.toA], [ch.fromB, ch.toB]]);
            const plans = panes.map((pane, side) => {
                const {doc} = pane.state, len = doc.length;
                const probes = new Map();
                const add = (a, b, flags = [true, true]) => {
                    if (0 <= a && a <= b && b <= len) probes.set(String([a, b, ...flags]), [[a, b], flags]);
                };
                for (const highlight of [false, true]) for (const gutter of [false, true]) {
                    add(0, len, [highlight, gutter]);
                }
                add(len, len);
                for (const pair of chunks) {
                    const [start, end] = pair[side];
                    add(0, start); add(start, start); add(start, start + 1);
                    add(start + 1, start + 1); add(end - 1, end - 1); add(end, len);
                }
                const flat = doc.toString();
                for (let i = 1; i < len; i++) {
                    if (/[\uD800-\uDBFF]/.test(flat[i - 1]) && /[\uDC00-\uDFFF]/.test(flat[i])) {
                        add(i, i); add(i, i + 1); add(i - 1, i);
                    }
                }
                return [...probes.values()].map(([vp, flags]) => [vp, flags, collect(pane, vp, flags)]);
            });
            return {docs: panes.map(pane => lineUnits(pane.state.doc)), chunks, plans};
        }

        const initial = frame();
        const steps = edits.map(([side, number, a, b, insert, event]) => {
            const pane = panes[side], line = pane.state.doc.line(number);
            const from = line.from + a, to = line.from + b;
            const tr = pane.state.update({changes: {from, to, insert: Text.of(insert)}, userEvent: event});
            pair.dispatch([tr], pane);
            return {edit: [side, from, to, insert.map(units), event], accepted: changes(tr.changes), ...frame()};
        });
        console.log(JSON.stringify({name, collapse, initial, steps}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
