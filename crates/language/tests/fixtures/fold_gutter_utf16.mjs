// node crates/language/tests/fixtures/fold_gutter_utf16.mjs <local-archive-root>
// Use stock plugin, marker, and click functions with fixed line blocks. No
// browser, event delivery, timers, or layout measurement are involved.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const [{EditorState, Text}, {foldEffect, foldedRanges, foldGutter, foldService, unfoldEffect}, {EditorView}] =
    await (async () => {
        const scratch = mkdtempSync(join(tmpdir(), 'unit-fold-gutter-'));
        try {
            const {pins, load} = pinnedModules(archives, scratch);
            assert.equal(pins.get('@codemirror/language').version, '6.13.1');
            assert.equal(pins.get('@codemirror/view').version, '6.44.0');
            assert.equal(pins.get('@codemirror/state').version, '6.7.6');
            for (const {name, version} of pins.values()) {
                const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
                assert(existsSync(path), `missing offline archive: ${path}`);
            }
            return await Promise.all(['state', 'language', 'view'].map(name => load(`@codemirror/${name}`)));
        } finally {
            rmSync(scratch, {recursive: true, force: true});
        }
    })();

const units = text => Array.from({ length: text.length }, (_, i) => text.charCodeAt(i));
const bounds = ([from, to]) => ({ from, to });
const doc = Text.of(['😀{', 'b\r\n\ud800', '}', 'section', 'end', '']);
const rules = [[[0, 3], [1, 9]], [[0, 10], [2, 10]], [[11, 18], [18, 22]]];
const layout = [[0, 10], [11, 22], [23, 23]].map(bounds);
const logical = Array.from({ length: doc.lines }, (_, i) => doc.line(i + 1));
const phrases = { 'Fold line': 'Hide\ud800', 'Unfold line': 'Show😀' };
const selection = { anchor: 5 };
// FoldMarker's only browser call in the default branch is createElement.
globalThis.document = { createElement: tag => {
    if (tag !== 'span') throw new Error(`Unexpected element: ${tag}`);
    return {};
} };

for (const [name, options, targets] of [
    ['stock', {}, [
        [[4, 8]], [[11, 18]], [[0, 10]], [[9, 10]], [[0, 3]], [[9, 9]],
        [[4, 8], [[1, 9], [2, 10], [2, 8]]], [[0, 3]], [[0, 3]],
    ]],
    ['text', { openText: '\ud800+', closedText: '😀-' }, [[[0, 3]], [[0, 3]]]],
    ['formatter', { markerDOM: open => ({ textContent: open ? 'on\ud800' : 'off😀' }) },
        [[[0, 3]], [[0, 3]]]],
]) {
    const extension = foldGutter(options);
    // Read the config supplied by the pinned gutter extension, not a replica.
    const [plugin, [, provider]] = extension;
    let queries = 0;
    const view = {
        state: EditorState.create({ doc, selection, extensions: [
            extension, EditorState.phrases.of(phrases), EditorState.readOnly.of(true),
            foldService.of((_, from, to) => {
                queries++;
                const range = rules.find(([[a, b]]) => a === from && b === to)?.[1];
                return range ? bounds(range) : null;
            }),
        ] }),
        viewport: { from: 0, to: doc.length },
    };
    const gutter = view.state.facet(provider.facet).find(item => item.class === 'cm-foldGutter');
    const describe = marker => {
        const node = marker.toDOM(view);
        return [marker.open ? 'open' : 'closed', units(node.textContent),
            node.title === undefined ? null : units(node.title)];
    };
    function project(blocks) {
        view.viewportLineBlocks = blocks;
        const instance = plugin.create(view);
        view.plugin = type => type === plugin ? instance : null;
        const rows = [];
        for (let cursor = gutter.markers(view).iter(); cursor.value; cursor.next()) {
            rows.push([cursor.from, ...describe(cursor.value)]);
        }
        return rows;
    }
    const effects = [];
    view.dispatch = spec => {
        const tr = view.state.update(spec);
        if (tr.docChanged || tr.selection || tr.scrollIntoView || tr.state.selection.main.head !== selection.anchor) {
            throw new Error('Click changed document or selection, or requested scrolling');
        }
        for (const effect of tr.effects) {
            const { from, to } = effect.value;
            effects.push(effect.is(foldEffect) ? ['fold', from, to] :
                effect.is(unfoldEffect) ? ['unfold', from, to] :
                effect.is(EditorView.announce) ? ['announce', effect.value] : ['unknown']);
        }
        view.state = tr.state;
    };
    const initial = { logical: project(logical), layout: project(layout) };
    const spacer = describe(gutter.initialSpacer(view));
    const steps = targets.map(([target, seed = []]) => {
        if (seed.length) view.state = view.state.update({ effects: seed.map(range => foldEffect.of(bounds(range))) }).state;
        queries = 0;
        const handled = gutter.domEventHandlers.click(view, bounds(target));
        const clickQueries = queries;
        const folds = [];
        for (let cursor = foldedRanges(view.state).iter(); cursor.value; cursor.next()) {
            folds.push([cursor.from, cursor.to]);
        }
        folds.sort(([a, b], [c, d]) => a - c || b - d);
        return {
            target, seed, handled, effects: effects.splice(0), clickQueries, folds,
            logical: project(logical), layout: project(layout),
        };
    });
    console.log(JSON.stringify({
        name, class: gutter.class, spacer, initial, steps,
        doc: logical.map(line => units(line.text)), rules, layout: layout.map(({ from, to }) => [from, to]),
        phrases: Object.entries(phrases).map(([key, value]) => [key, units(value)]), selection: selection.anchor,
        text: options.openText === undefined ? null : [units(options.openText), units(options.closedText)],
    }));
}
