// node crates/view/tests/fixtures/utf16_line_numbers.mjs <local-archives>
// Run the pinned gutter on host-supplied stored line starts. Record text nodes
// and marker classes only. The DOM stub does not measure or paint anything.
import assert from 'node:assert/strict';
import {accessSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'stock-line-numbers-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/view').version, '6.44.0');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    for (const name of ['@codemirror/view', '@codemirror/state', '@marijn/find-cluster-break',
        'style-mod', 'crelt', 'w3c-keyname']) {
        const {version} = pins.get(name);
        accessSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`));
    }
    const {Compartment, EditorSelection: S, EditorState, Prec, RangeSet, Text} = await load('@codemirror/state');
    const {BlockType, GutterMarker, ViewPlugin, highlightActiveLineGutter, lineNumberMarkers,
        lineNumbers} = await load('@codemirror/view');

    class Node {
        children = [];
        style = {cssText: ''};
        get firstChild() { return this.children[0] ?? null; }
        get nextSibling() {
            const nodes = this.parentNode?.children;
            return nodes?.[nodes.indexOf(this) + 1] ?? null;
        }
        setAttribute() {}
        appendChild(node) { this.insertBefore(node, null); }
        insertBefore(node, before) {
            node.remove();
            const i = before == null ? this.children.length : this.children.indexOf(before);
            assert(i >= 0);
            this.children.splice(i, 0, node);
            node.parentNode = this;
        }
        removeChild(node) {
            assert.equal(node.parentNode, this);
            node.remove();
        }
        remove() {
            if (!this.parentNode) return;
            const {children} = this.parentNode;
            children.splice(children.indexOf(this), 1);
            this.parentNode = null;
        }
    }
    globalThis.document = {
        createElement: () => new Node(),
        createTextNode(data) { return Object.assign(new Node(), {data}); },
    };

    const stock = lineNumbers();
    const definition = stock.flat().find(ext => ext instanceof ViewPlugin);
    const pluginFacet = definition.extension.at(-1).facet;
    const hex = s => Array.from({length: s.length}, (_, i) =>
        s.charCodeAt(i).toString(16).padStart(4, '0')).join('');
    function probe(state, numbers) {
        const scrollDOM = new Node(), contentDOM = new Node();
        scrollDOM.appendChild(contentDOM);
        const view = {scrollDOM, contentDOM, contentHeight: 0, scaleY: 1, documentPadding: {top: 0}};
        function layout(state, numbers) {
            view.state = state;
            const lines = numbers.map(n => state.doc.line(n));
            view.viewport = {from: lines[0]?.from ?? 0, to: lines.at(-1)?.to ?? 0};
            view.viewportLineBlocks = lines.map(({from, to}) =>
                ({from, to, type: BlockType.Text, top: 0, bottom: 0, height: 0}));
        }
        layout(state, numbers);
        const installed = state.facet(pluginFacet).some(({plugin}) => plugin === definition);
        const plugin = installed ? definition.create(view) : null;
        return {
            print(name) {
                const gutter = plugin?.gutters[0];
                if (!gutter) return console.log(name + '\toff');
                assert.equal(plugin.gutters.length, 1);
                assert.equal(gutter.dom.className, 'cm-gutter cm-lineNumbers');
                assert.equal(gutter.config.side, 'before');
                const spacer = gutter.spacer.dom.children;
                assert.equal(spacer.length, 1);
                assert.equal(gutter.elements.length, numbers.length);
                const rows = gutter.elements.map(({markers, dom}, i) => {
                    const from = view.viewportLineBlocks[i].from;
                    const classes = markers.map(m => m.elementClass).filter(Boolean);
                    assert.equal(dom.className, ['cm-gutterElement', ...classes].join(' '));
                    let j = 0;
                    const fields = markers.map(m =>
                        m.elementClass + '=' + (m.toDOM ? hex(dom.children[j++].data) : '-'));
                    assert.equal(j, dom.children.length);
                    return `${numbers[i]}:${from}:${fields.join(',')}`;
                });
                console.log([name, gutter.config.class, hex(spacer[0].data), ...rows].join('\t'));
            },
            update(next, nextNumbers) {
                const startState = view.state;
                numbers = nextNumbers;
                layout(next, numbers);
                plugin.update({view, state: next, startState, docChanged: next.doc !== startState.doc,
                    viewportChanged: true, geometryChanged: false});
            },
        };
    }

    const doc = Text.of(['A\r\n😀\ud800', '', '\udc00\nx\r', '']);
    const selection = S.create([[4, 4], [5, 6], [7, 7], [12, 10], [13, 13]].map(([a, h]) => S.range(a, h)));
    class ClassMarker extends GutterMarker {
        constructor(elementClass) { super(); this.elementClass = elementClass; }
    }
    class LabelMarker extends ClassMarker {
        constructor(elementClass, label) { super(elementClass); this.label = label; }
        toDOM() { return document.createTextNode(this.label); }
    }
    const extras = [EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of('||'),
        highlightActiveLineGutter(),
        lineNumberMarkers.of(RangeSet.of([
            new ClassMarker('local').range(0), new LabelMarker('interior', 'ignore').range(4),
            new LabelMarker('empty', '').range(7), new LabelMarker('first', '\udc00').range(8),
            new LabelMarker('second', '\ud800').range(8),
        ])),
        Prec.high(lineNumberMarkers.of(RangeSet.of([new ClassMarker('early').range(8)])))];
    const stored = numbers => EditorState.create({doc, selection, extensions: [extras, numbers]});
    probe(stored([]), [1]).print('inactive');
    probe(EditorState.create({extensions: stock}), [1]).print('empty');
    probe(stored(stock), [1, 2, 3, 4]).print('stored');
    probe(stored(stock), [2, 3]).print('requested');
    probe(stored(stock), []).print('spacer-only');

    const slot = new Compartment();
    let state = stored([stock, slot.of([])]);
    const calls = [];
    function formatNumber(n, state) {
        calls.push(n);
        return n === 1 ? '' :
            state.doc.line(1).text[5] + `:${n}/${state.doc.lines}\0😀` + state.doc.line(3).text[0];
    }
    const custom = () => lineNumbers({formatNumber});
    for (const [name, ext] of [
        ['custom-first', [Prec.high(custom()), custom()]],
        ['default-first', [Prec.low(custom()), custom()]],
        ['removed', []],
    ]) {
        state = state.update({effects: slot.reconfigure(ext)}).state;
        probe(state, [1, 2, 3, 4]).print(name);
    }
    console.log(['calls', ...calls].join('\t'));
    assert.throws(() => stored([Prec.high(custom()), lineNumbers({formatNumber: n => String(n)})]),
        /Config merge conflict for field formatNumber/);
    console.log('conflict\ttrue');

    const blanks = count => Text.of(Array(count).fill(''));
    state = EditorState.create({doc: blanks(9), extensions: stock});
    const sizing = probe(state, [9]);
    sizing.print('width-9');
    for (const [name, count] of [['width-10', 10], ['width-down-to-9', 9],
        ['width-99', 99], ['width-100', 100], ['width-down-to-99', 99]]) {
        state = state.update({changes: {from: 0, to: state.doc.length, insert: blanks(count)}}).state;
        sizing.update(state, [count]);
        sizing.print(name);
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
