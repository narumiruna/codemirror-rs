// node merge_visible_revert_utf16.mjs <offline archive root> > merge_visible_revert_utf16.jsonl
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

// Only the element operations used by Merge's control methods. No geometry,
// button reuse, event routing, or transaction behavior is implemented here.
class Element {
    children = [];
    parentNode = null;
    style = {};
    dataset = {};
    listeners = {};
    get firstChild() { return this.children[0] ?? null; }
    get nextSibling() {
        const children = this.parentNode?.children;
        return children?.[children.indexOf(this) + 1] ?? null;
    }
    set textContent(value) {
        for (const child of [...this.children]) child.remove();
        this.text = value;
    }
    setAttribute(name, value) { if (name === 'data-chunk') this.dataset.chunk = value; }
    addEventListener(name, fn) { this.listeners[name] = fn; }
    insertBefore(child, next) {
        assert.equal(child.parentNode, null);
        const index = next ? this.children.indexOf(next) : this.children.length;
        assert(index >= 0);
        this.children.splice(index, 0, child);
        child.parentNode = this;
        return child;
    }
    appendChild(child) { return this.insertBefore(child, null); }
    remove() {
        const siblings = this.parentNode.children;
        siblings.splice(siblings.indexOf(this), 1);
        this.parentNode = null;
    }
}

const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const pack = lines => {
    const rows = [];
    for (let i = 0; i < lines.length; i++) {
        if (i > 0 && lines[i - 1] === lines[i]) rows.at(-1)[1]++;
        else rows.push([units(lines[i]), 1]);
    }
    return rows;
};
const changes = set => {
    const rows = [];
    set.iterChanges((a, z, b, w, insert) => rows.push([a, z, b, w, pack(insert.toJSON())]), true);
    return rows;
};
const pad = Array(85).fill('shared alpha 012345');
const cases = [
    {name: 'aligned lane, shifted chunk indexes and button reuse',
        lines: [
            ['head 😀', 'old \ud800', ...pad, 'marker dog', ...pad, 'end A \ud800'],
            ['head 😀', 'new \udc00', 'extra \ud800', ...pad, 'marker dog', ...pad, 'end B \udc00'],
        ], separator: ['\n', '\n'], steps: [
            {measure: 'full'},
            {edit: ['dog', 'lions 🦁\nadded \udc00']},
            {click: [0, 1, 'reject']}, // The old tail button now targets the new middle chunk.
            {measure: 'full'},
            {measure: 'B before middle'},
            {measure: 'B at tail'},
            {click: [3, 0, 'allow']}, // Removed button, even though index 0 still exists.
            {measure: 'A inside surrogate'},
            {config: {orientation: 'b-a'}}, {measure: 'full'},
            {config: {orientation: 'b-a'}}, {measure: 'full'},
            {config: {revertControls: 'a-to-b'}}, {measure: 'full'},
            {config: {revertControls: null}}, {measure: 'full'},
            {config: {revertControls: 'b-to-a'}}, {measure: 'A after first start'},
        ]},
    {name: 'inclusive endpoints and mixed separators with accepted and rewritten edits',
        lines: [['😀\r\nhead', 'old \ud800', 'keep \udc00', ''],
            ['😀\r\nhead', 'new \udc00', 'extra \ud800', 'keep \udc00', 'last \ud800', '']],
        separator: ['\r\n', '\n'], steps: [
            {measure: 'A before first'},
            {measure: 'first ends, A inside content CRLF'},
            {click: [1, 0, 'allow']},
            {config: {orientation: 'b-a', revertControls: 'b-to-a'}},
            {measure: 'tail point'},
            {click: [4, 0, 'rewrite']},
            {measure: 'tail point'},
            {click: [4, 0, 'allow']},
        ]},
    {name: 'EOF insertion and click after last chunk disappears',
        lines: [['head 😀', ''], ['head 😀', 'tail \udc00', '']],
        separator: ['\n', '\n'], steps: [
            {config: {revertControls: 'b-to-a'}}, {measure: 'tail point'},
            {click: [1, 0, 'allow']}, {click: [1, 0, 'allow']}, {measure: 'full'},
        ]},
];

assert.equal(process.argv.length, 3, 'provide local npm archives');
const root = mkdtempSync(join(tmpdir(), 'merge-visible-revert.'));
try {
    const {install, load, pins, installed} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const pin = pins.get('@codemirror/merge');
    assert.equal(pin.version, '6.13.0');
    appendFileSync(install(pin.name).url, '\nexport {ChunkField, Spacers};\n');
    const {MergeView, Chunk, ChunkField, Spacers} = await load(pin.name);
    const {EditorState, Text, Transaction} = await load('@codemirror/state');
    console.log(JSON.stringify({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })}));
    globalThis.document = {createElement: () => new Element()};
    for (const {name, lines, separator, steps} of cases) {
        // Supply state, element primitives, and controlled layout to the real
        // setup/reconfigure, measure, revertClicked, and dispatch methods.
        const pair = Object.assign(Object.create(MergeView.prototype), {
            editorDOM: new Element(), revertDOM: null, scheduleMeasure() {},
        });
        const docs = lines.map(lines => Text.of(lines));
        pair.chunks = Chunk.build(...docs);
        let mode = 'allow', proposal, accepted;
        const panes = docs.map((doc, side) => {
            const wrapper = pair.editorDOM.appendChild(new Element());
            return {
                dom: wrapper.appendChild(new Element()), scrollDOM: {offsetTop: 0}, documentTop: 0,
                state: EditorState.create({doc, extensions: [Spacers,
                    ChunkField.init(() => pair.chunks), EditorState.lineSeparator.of(separator[side]),
                    EditorState.changeFilter.of(tr => {
                        if (tr.docChanged) proposal = changes(tr.changes);
                        return !tr.isUserEvent('revert') || mode !== 'reject';
                    }),
                    EditorState.transactionFilter.of(tr => tr.isUserEvent('revert') && mode === 'rewrite'
                        ? {changes: {from: 1, insert: '\udfff!'}, userEvent: 'revert'} : tr),
                ]}),
                get contentHeight() {
                    return this.state.doc.lines * 20 + spacers(this).reduce((h, row) => h + Math.max(row[1], 0), 0);
                },
                dispatch(spec) {
                    const tr = this.state.update(spec);
                    if (tr.annotation(Transaction.userEvent) || spec.changes) {
                        accepted = {side, changes: changes(tr.changes), event: tr.annotation(Transaction.userEvent) ?? null};
                    }
                    pair.dispatch([tr], this);
                },
                update(trs) { this.state = trs.at(-1).state; },
            };
        });
        [pair.a, pair.b] = panes;
        pair.setupRevertControls(true, false);
        const starts = chunk => [chunk.fromA, chunk.fromB];
        const pos = (chunk, i) => starts(pair.chunks.at(chunk))[i];
        const snapshot = () => ({docs: panes.map(pane => pack(pane.state.doc.toJSON())),
            chunks: pair.chunks.map(ch => [ch.fromA, ch.toA, ch.fromB, ch.toB])});
        const spacers = pane => {
            const list = [];
            for (let it = pane.state.field(Spacers).iter(); it.value; it.next()) {
                list.push([it.from, it.value.spec.widget.height, it.value.spec.side > 0]);
            }
            return list;
        };
        let previous = [];
        const controls = [];
        const trace = steps.map(({measure, click, edit, config}, n) => {
            if (config) {
                const old = pair.revertDOM;
                pair.reconfigure(config);
                if (old !== pair.revertDOM) previous = [];
                return {config};
            }
            proposal = accepted = null;
            if (edit) {
                const [needle, insert] = edit;
                const from = pair.a.state.doc.toString().indexOf(needle);
                assert(from >= 0);
                const to = from + needle.length;
                pair.a.dispatch({changes: {from, to, insert}, userEvent: 'input'});
                return {edit: [from, to, units(insert)], proposal, accepted, ...snapshot()};
            }
            if (click) {
                const [round, slot] = click;
                mode = click[2];
                let handled = false;
                const target = new Element();
                assert(controls[round]?.[slot], `no button in ${name}, step ${n}`);
                controls[round][slot].appendChild(target);
                pair.revertDOM.listeners.mousedown({target, preventDefault() { handled = true; }});
                target.remove();
                mode = 'allow';
                return {click, handled, proposal, accepted, ...snapshot()};
            }
            const viewports = panes.map(pane => [0, pane.state.doc.length]);
            switch (measure) {
                case 'B before middle': viewports[1][1] = pos(1, 1) - 1; break;
                case 'B at tail': viewports[1][0] = pos(-1, 1); break;
                case 'A inside surrogate': viewports[0][0] = 6; break;
                case 'A after first start': viewports[0][0] = pos(0, 0) + 1; break;
                case 'A before first': viewports[0][1] = pos(0, 0) - 1; break;
                case 'first ends, A inside content CRLF':
                    viewports[0] = [3, pos(0, 0)]; viewports[1][1] = pos(0, 1); break;
                case 'tail point': viewports.forEach((vp, i) => { vp[0] = vp[1] = pos(-1, i); }); break;
                default: assert.equal(measure, 'full');
            }
            const queries = [];
            panes.forEach((pane, i) => {
                const [from, to] = viewports[i];
                pane.viewport = {from, to};
                pane.lineBlockAt = at => {
                    const top = (pane.state.doc.lineAt(at).number - 1) * 20 + 0.5 + spacers(pane)
                        .filter(([pos]) => pos < at).reduce((h, row) => h + Math.max(row[1], 0), 0);
                    queries.push([i, at, top]);
                    return {top};
                };
            });
            const old = panes.map(spacers);
            pair.measure();
            const buttons = controls[n] = [...(pair.revertDOM?.children ?? [])];
            const visible = buttons.map(el => {
                const chunk = Number(el.dataset.chunk);
                return [chunk, previous.indexOf(el), ...starts(pair.chunks[chunk]), parseFloat(el.style.top), el.text];
            });
            previous = buttons;
            return {measure, viewports, old, queries, spacers: panes.map(spacers), visible};
        });
        console.log(JSON.stringify({name, lines: lines.map(pack), separator: separator.map(units), trace}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
