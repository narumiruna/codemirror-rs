// node merge_alignment_utf16.mjs <offline archive root> > merge_alignment_utf16.jsonl
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const root = mkdtempSync(join(tmpdir(), 'merge-alignment-utf16.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {install, load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const pin = pins.get('@codemirror/merge');
    assert.equal(pin.version, '6.13.0');
    appendFileSync(install(pin.name).url, '\nexport {Spacers, adjustSpacers, updateSpacers, Spacer};\n');
    const {Chunk, Spacers, adjustSpacers, updateSpacers, Spacer} = await load(pin.name);
    const {EditorState, Text} = await load('@codemirror/state');
    const {Decoration} = await load('@codemirror/view');
    const list = state => {
        const rows = [];
        for (let it = state.field(Spacers).iter(); it.value; it.next()) {
            rows.push([it.from, it.value.spec.widget.height, it.value.spec.side > 0]);
        }
        return rows;
    };
    const view = lines => ({
        state: EditorState.create({doc: Text.of(lines), extensions: Spacers}),
        dispatch(spec) { this.state = this.state.update(spec).state; this.changed = true; },
    });
    const seed = (view, spacers) => view.dispatch({effects: adjustSpacers.of(Decoration.set(
        spacers.map(([at, height, after]) =>
            Decoration.widget({block: true, widget: new Spacer(height), side: after ? 1 : -1}).range(at)),
    ))});
    const exactWidth = width => ['😀 first\r\nend', 'x'.repeat(width - '😀 first\r\nend'.length - 1)];
    const cases = [
        {name: 'surrogate interior at exactly 1000', a: exactWidth(1000), rounds: [{viewports: [1, 1], heights: [120, 60], excess: [15, 0]}]},
        {name: 'asymmetric viewport inside a surrogate at 1001', a: exactWidth(1001), rounds: [{viewports: [0, 1], heights: [120, 60], excess: [15, 0]}, {viewports: [1, 1], heights: [120, 60], excess: [15, 0]}]},
        {name: 'viewport between content CR and LF', a: exactWidth(1001), rounds: [{viewports: [9, 9], heights: [120, 60], excess: [15, 0]}]},
        {name: 'positive, zero and signed bottom spacers', a: ['\ud800a'], rounds: [
            {heights: [20, 20]}, {heights: [20.005, 20]}, {heights: [19.995, 20]}, {heights: [30, 20]},
        ]},
        {name: 'negative bottom spacer on first measurement', a: ['\udc00'], rounds: [{heights: [20.005, 20]}]},
        {name: 'comparison ignores side and keeps prior widget', a: [''], initial: [[[0, 5, false]], []], rounds: [{heights: [20, 20]}]},
        {name: 'spacers across a changed chunk and at EOF', a: ['head 😀', 'old \ud800', 'common \udc00', 'end 😀'],
            b: ['head 😀', 'new \udc00', 'extra', 'common \udc00', 'end 😀'], rounds: [
                {tops: [0, 6], heights: [80, 140]}, {tops: [0, 6.5], heights: [140, 140]},
            ], edits: [
                {side: 0, changes: [[6, 6, '\ud800'], [12, 12, '🍋']]},
                {side: 0, changes: [[16, 17, '']]},
                {side: 0, changes: [[30, 31, '\udc00']]},
            ]},
        {name: 'empty peer and virtual chunk end', a: ['old 😀', 'final', ''], b: [''], rounds: [{heights: [60, 20]}]},
    ];
    console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity}));
    for (const {name, a, b = a, initial, rounds, edits = []} of cases) {
        const views = [view(a), view(b)];
        if (initial) views.forEach((pane, i) => seed(pane, initial[i]));
        const chunks = Chunk.build(views[0].state.doc, views[1].state.doc);
        const measurements = rounds.map(({tops = [0, 0], heights, viewports = [0, 0], excess = [0, 0]}) => {
            const old = views.map(pane => list(pane.state));
            const queries = [];
            views.forEach((pane, i) => {
                const doc = pane.state.doc;
                pane.changed = false;
                pane.documentTop = tops[i];
                pane.contentHeight = heights[i];
                pane.viewport = {from: viewports[i], to: doc.length};
                pane.lineBlockAt = at => {
                    const rows = (doc.lineAt(at).number - 1) * 20;
                    const contribution = old[i].filter(([pos]) => pos < at)
                        .reduce((sum, [, height]) => sum + Math.max(height, 0), 0);
                    const top = rows + contribution + (at === 0 ? 0 : excess[i]);
                    queries.push([i, at, top]);
                    return {top};
                };
            });
            updateSpacers(...views, chunks);
            const updates = views.map(pane => pane.changed ? list(pane.state) : null);
            return {tops, heights, viewports, old, queries, updates};
        });
        const steps = edits.map(({side, changes}) => {
            const pane = views[side];
            pane.dispatch({changes: changes.map(([from, to, insert]) => ({from, to, insert}))});
            return {side, changes: changes.map(([from, to, insert]) => [from, to, units(insert)]),
                lines: pane.state.doc.toJSON().map(units), spacers: list(pane.state)};
        });
        console.log(JSON.stringify({name, lines: [a.map(units), b.map(units)], measurements, steps}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
