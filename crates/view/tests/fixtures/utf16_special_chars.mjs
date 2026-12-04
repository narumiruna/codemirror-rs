// Run from the repository root:
// node crates/view/tests/fixtures/utf16_special_chars.mjs <local-archives> > utf16_special_chars.tsv
// The real stock ViewPlugin and its widgets run with supplied UTF-16 geometry.
// The small DOM stub records widget fields only; it does not lay out an editor.
import assert from 'node:assert/strict';
import {accessSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'stock-special-chars-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/view').version, '6.44.0');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    // Preflight the full dependency closure. Do not use the helper's download path.
    for (const name of ['@codemirror/view', '@codemirror/state', '@marijn/find-cluster-break',
        'style-mod', 'crelt', 'w3c-keyname']) {
        const {version} = pins.get(name);
        accessSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`));
    }
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {EditorView, ViewPlugin, highlightSpecialChars} = await load('@codemirror/view');
    globalThis.document = {
        createElement(tag) {
            assert.equal(tag, 'span');
            return {style: {}, setAttribute(name, value) { this[name] = value; }};
        },
    };

    const width = 12, scaleX = 2;
    function print(name, doc, {interval, visible, options = [], installed = true} = {}) {
        const stock = installed ? highlightSpecialChars() : [];
        const state = EditorState.create({doc, extensions: [...stock, ...options]});
        const range = ([from, to]) => ({from, to});
        interval ??= [0, state.doc.length];
        visible ??= [interval];
        const view = {state, viewport: range(interval), visibleRanges: visible.map(range),
            defaultCharacterWidth: width, scaleX};
        const definition = stock.find(ext => ext instanceof ViewPlugin);
        const plugin = definition?.create(view);
        view.plugin = key => key === definition ? plugin : undefined;
        const fields = [];
        for (const provide of state.facet(EditorView.decorations)) {
            const set = provide(view);
            for (let i = set.iter(); i.value; i.next()) {
                const widget = i.value.spec.widget;
                const span = widget.toDOM(view);
                if (span.className === 'cm-tab') {
                    assert.equal(span.textContent, '\t');
                    const columns = widget.width / (width / scaleX);
                    assert.equal(span.style.width, `${columns * width / scaleX}px`);
                    fields.push(`${i.from}:${i.to}:tab:${columns}`);
                } else {
                    assert.equal(span.className, 'cm-specialChar');
                    assert.equal(span['aria-label'], span.title);
                    const desc = span.title.replace(/[^\x20-\x7e]/g,
                        ch => `\\u${ch.charCodeAt(0).toString(16).padStart(4, '0')}`);
                    fields.push(`${i.from}:${i.to}:char:${widget.code.toString(16)}:${span.textContent.charCodeAt(0).toString(16)}:${desc}`);
                }
            }
        }
        console.log([name, ...fields].join('\t'));
    }

    // With no document.body, the actual stock config takes its tab fallback.
    const tabText = Text.of(['a\u0301💩\t\ud800x\u200d\t\t\n\t\udc00\t', '\t\tA\t']);
    const tabOptions = [EditorState.tabSize.of(4)];
    print('tab-fallback', tabText, {options: tabOptions});
    print('tab-clipped-prefix', tabText, {interval: [3, 10], options: tabOptions});
    print('tab-offset-prefix', tabText, {interval: [7, 10], options: tabOptions});

    const tabSlot = new Compartment();
    const stock = highlightSpecialChars();
    const startState = EditorState.create({doc: '💩\t\n\ud800\t', extensions: [stock, tabSlot.of(tabOptions)]});
    const viewport = {from: 0, to: startState.doc.length};
    const view = {state: startState, viewport, visibleRanges: [viewport], defaultCharacterWidth: width, scaleX};
    const definition = stock.find(ext => ext instanceof ViewPlugin);
    const cache = definition.create(view);
    function cacheRow(name, plugin = cache) {
        const cells = [];
        for (let i = plugin.decorations.iter(); i.value; i.next()) {
            cells.push(`${i.from}:${i.to}:tab:${i.value.spec.widget.width / (width / scaleX)}`);
        }
        console.log([name, ...cells].join('\t'));
    }
    function updateCache(spec, viewportMoved = false, interval = null) {
        const startState = view.state, tr = startState.update(spec), state = tr.state;
        view.state = state;
        view.viewport = interval ?? {from: 0, to: state.doc.length};
        view.visibleRanges = [view.viewport];
        cache.update({view, state, startState, changes: tr.changes, docChanged: tr.docChanged, viewportMoved});
    }
    cacheRow('cache-initial');
    updateCache({effects: tabSlot.reconfigure(EditorState.tabSize.of(8))});
    cacheRow('cache-tab-size');
    updateCache({selection: {anchor: 1}});
    cacheRow('cache-selection');
    updateCache({changes: {from: 0, to: 1, insert: 'ab'}});
    cacheRow('cache-first-line-edit');
    updateCache({}, true, {from: 5, to: 7});
    cacheRow('cache-moved');
    updateCache({changes: {from: 6, to: 7, insert: 'x'}}, false, {from: 5, to: 7});
    cacheRow('cache-delete-tab');
    view.viewport = {from: 0, to: view.state.doc.length};
    view.visibleRanges = [view.viewport];
    cacheRow('cache-fresh-view', definition.create(view));

    // Native tab-size branch, before any instance has cached browser support.
    document.body = {style: {tabSize: ''}};
    print('native-tabs', tabText, {options: tabOptions});
    print('inactive', '\0\t\u200b', {installed: false});
    print('stock', Text.of([
        '\0\x07\x08\n\x0b\r\x1b\x1f \x7f\x9f\u00ad\u061c\u200b\u200c\u200d\u200e\u200f',
        '\u2028\u2029\u202a\u202c\u202d\u202e\u2066\u2067\u2068\u2069\ufeff\ufff8\ufff9\ufffa\ufffb\ufffc\ufffd\ud800A\udc00💩\x01',
    ]));
    print('default-breaks', 'A\r\n\0\r\x07\n\x1b');
    const literal = [EditorState.lineSeparator.of('::'), EditorState.phrases.of({'Control character': '\ud800$!💩'})];
    print('literal-separator', 'A\r\n::\u200b\r:\n::\0', {options: literal});
    const pairText = '\0💩\x07🔒\x08';
    print('pair-interiors', pairText, {interval: [2, 5]});
    print('pair-with-context', pairText, {interval: [0, 7], visible: [[2, 5]]});
    print('merged-context-with-hidden-line', Text.of(['A\0B\x07C\x08D', 'q\0q', 'a\u200bb']),
        {interval: [0, 15], visible: [[2, 3], [4, 5], [12, 13]]});
    print('empty-visible', pairText, {visible: []});

    const long = Array(2016).fill('x');
    for (const pos of [4, 15, 1990, 2006]) {
        long[pos] = '\ud83d';
        long[pos + 1] = '\udca9';
    }
    for (const pos of [1, 2, 3, 6, 1004, 1005, 1006, 1007, 2005, 2008, 2009]) long[pos] = '\x1b';
    print('context-1000-units', long.join(''), {interval: [0, long.length], visible: [[1005, 1007]]});
    print('context-exact-edges', long.join(''), {interval: [0, long.length], visible: [[1002, 1009]]});
} finally {
    rmSync(root, {recursive: true, force: true});
}
