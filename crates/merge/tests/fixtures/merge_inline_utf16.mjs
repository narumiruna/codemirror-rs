// node merge_inline_utf16.mjs <offline archive root> > merge_inline_utf16.jsonl
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply the local npm archive directory');
const scratch = mkdtempSync(join(tmpdir(), 'merge-inline-utf16.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {install, load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    // Call the pinned projection that fills the decoration and gutter builders.
    appendFileSync(install('@codemirror/merge').url, '\nexport {overrideChunkInline, buildChunkDeco, getChunkDeco, deletedChunks};\n');
    const {getChunks, overrideChunkInline, buildChunkDeco, getChunkDeco, deletedChunks, unifiedMergeView} = await load('@codemirror/merge');
    const {EditorState, RangeSetBuilder, Text} = await load('@codemirror/state');
    const cases = [
        ['delete lone surrogate', ['left \\ x \ud800 right'], ['left \\ x  right'], [true]],
        ['changed lone surrogate in shared text', ['keep 😀 [\udc00] tail'], ['keep 😀 [\ud800] tail'], [true]],
        ['replacement of a supplementary scalar', ['keep [😀] tail'], ['keep [😄] tail'], [true]],
        ['insert without deletion', ['keep 😀 ! tail'], ['keep 😀 !? tail'], [true]],
        ['decline exact budget', ['abcd'], ['XYcd'], [false]],
        ['decline inserted line', ['keep 😀 [abc] tail'], ['keep 😀', '[abc] tail'], [false]],
        ['empty draft retains deletion anchor', ['old \ud800', 'old row'], [''], [false]],
        ['changed final blank line', ['keep 😀', 'old'], ['keep 😀', 'new', ''], [false]],
        ['deleted content CR at line end', ['keep 😀 !\r', 'tail'], ['keep 😀 !?', 'tail'], [true]],
        ['deleted content LF', ['keep 😀 ![!\n?]. tail', 'keep'], ['keep 😀 ![?]. tail', 'keep'], [false]],
        ['inserted content LF', ['keep 😀 ![?]. tail', 'keep'], ['keep 😀 ![!\n?]. tail', 'keep'], [true]],
        ['content line feeds and stored breaks', ['X+\r\n? 😀', '+-Y'], ['A+?\n? 😀', '+-B'], [true]],
        ['nine lines in one chunk', Array.from({length: 9}, (_, i) => `prefix(${i})=a; long tail`),
            Array.from({length: 9}, (_, i) => `prefix(${i})=b; long tail`), [true]],
        ['ten lines in one chunk', Array.from({length: 10}, (_, i) => `prefix(${i})=a; long tail`),
            Array.from({length: 10}, (_, i) => `prefix(${i})=b; long tail`), [false]],
        ['separate inline and block chunks', ['prefix a long tail', 'same', 'same', '', 'abcd'],
            ['prefix z long tail', 'same', 'same', '', 'wxyz'], [true, false]],
        ['deletion on a later line', ['same 😀', 'left [\udc00] tail'], ['same 😀', 'left [] tail'], [true]],
        ['retained inline plan after a remote accepted edit',
            ['prefix line to edit', 'x'.repeat(1200), 'left [\udc00] tail'],
            ['prefix line to edit', 'x'.repeat(1200), 'left [] tail'], [true], 'z'],
    ];
    const {version, integrity} = pins.get('@codemirror/merge');
    assert.equal(version, '6.13.0');
    const inspect = (state, original) => getChunks(state).chunks.map(chunk => {
            const {fromA, toA, fromB, toB, changes} = chunk;
            const spans = changes.map(ch => [fromA + ch.fromA, fromA + ch.toA, fromB + ch.fromB, fromB + ch.toB]);
            const decorations = new RangeSetBuilder(), gutter = new RangeSetBuilder();
            let plan = null;
            if (overrideChunkInline(state, chunk, decorations, gutter)) {
                plan = {lines: [], deleted: [], changed: []};
                let nextDeletion = 0;
                const deletes = spans.filter(([from, to]) => from < to);
                for (let cursor = decorations.finish().iter(); cursor.value; cursor.next()) {
                    const {from, to, value: {spec}} = cursor;
                    if (spec.widget) {
                        const [start, end, at] = deletes[nextDeletion++];
                        assert.equal(from, at);
                        assert.equal(to, at);
                        assert.equal(spec.widget.text, original.sliceString(start, end));
                        plan.deleted.push([at, start, end, units(spec.widget.text)]);
                    } else if (spec.class === 'cm-inlineChangedLine') {
                        assert.equal(from, to);
                        plan.lines.push(from);
                    } else {
                        assert.equal(spec.class, 'cm-changedText');
                        plan.changed.push([from, to]);
                    }
                }
                assert.equal(nextDeletion, deletes.length);
                const markers = [];
                for (let cursor = gutter.finish().iter(); cursor.value; cursor.next()) {
                    assert.equal(cursor.value.elementClass, 'cm-inlineChangedLineGutter');
                    markers.push(cursor.from);
                }
                assert.deepEqual(markers, plan.lines);
            }
            const block = [true, false].map(highlight => {
                if (fromB === toB) return null;
                const builder = new RangeSetBuilder();
                buildChunkDeco(chunk, state.doc, false, highlight, builder, null);
                const paint = {lines: [], inserted: null, changed: []};
                for (let cursor = builder.finish().iter(); cursor.value; cursor.next()) {
                    const {from, to, value: {spec}} = cursor;
                    if (spec.class === 'cm-changedLine') {
                        assert.equal(from, to);
                        paint.lines.push(from);
                    } else if (spec.class === 'cm-insertedLine') {
                        assert.equal(spec.tagName, 'ins');
                        // The native plan clips the virtual final endpoint before rendering.
                        paint.inserted = [from, Math.min(to, state.doc.length)];
                    } else {
                        assert.equal(spec.class, 'cm-changedText');
                        paint.changed.push([from, to]);
                    }
                }
                assert(paint.inserted);
                return paint;
            });
            return {ranges: [fromA, toA, fromB, toB], spans, plan, block};
    });
    function inspectViewports(state) {
        const ranges = [[0, state.doc.length], [state.doc.length, state.doc.length]];
        const first = getChunks(state).chunks[0];
        if (first && first.fromB < first.toB) {
            ranges.push([Math.min(first.fromB + 1, state.doc.length), Math.min(first.toB, state.doc.length)]);
        }
        const high = state.doc.toString().indexOf('😀');
        if (high >= 0) ranges.push([high + 1, state.doc.length]);
        return ranges.map(([from, to]) => {
            const markers = [];
            state.field(deletedChunks).between(from, to, at => markers.push([at, 'deleted-block']));
            getChunkDeco({state, viewport: {from, to}}).gutter.between(from, to, (at, _end, value) => {
                const kind = value.elementClass === 'cm-inlineChangedLineGutter' ? 'inline-changed-line' : 'changed-line';
                markers.push([at, kind]);
            });
            markers.sort((a, b) => a[0] - b[0]);
            return [[from, to], markers];
        });
    }
    for (const [name, a, b, inline, insert] of cases) {
        const original = Text.of(a);
        const state = EditorState.create({doc: Text.of(b), extensions: unifiedMergeView({
            original, allowInlineDiffs: true, syntaxHighlightDeletions: false,
        })});
        const chunks = inspect(state, original);
        assert.deepEqual(chunks.map(chunk => chunk.plan != null), inline, name);
        let after;
        if (insert) {
            const edited = state.update({changes: {from: 0, insert}}).state;
            assert.equal(getChunks(state).chunks.at(-1).changes, getChunks(edited).chunks.at(-1).changes);
            after = {insert: units(insert), chunks: inspect(edited, original), viewports: inspectViewports(edited)};
        }
        console.log(JSON.stringify({version, integrity, name, a: a.map(units), b: b.map(units), chunks,
            viewports: inspectViewports(state), after}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
