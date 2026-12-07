// node crates/state/tests/fixtures/utf16_state_audit.mjs target/cm-reference/archives
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'unit-state-audit-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {ChangeSet, Compartment, EditorSelection, EditorState, Facet, RangeSet, RangeValue, StateField, Text, Transaction} = await load('@codemirror/state');
    const out = {};
    const slot = new Compartment(), calls = [];
    let dirty = false;
    const field = StateField.define({create: () => ({}), update: value => value, compare(a, b) {
        calls.push(['compare', a === b, dirty]);
        return !dirty;
    }});
    const facet = Facet.define();
    const provider = facet.from(field, value => { calls.push(['project']); return value; });
    let state = EditorState.create({extensions: [field, slot.of(provider)]});
    const initial = state;
    out.field = [];
    const observe = () => out.field.push([calls.splice(0), state.field(field) === initial.field(field),
        state.facet(facet) === initial.facet(facet), state.facet(facet).length]);
    observe();
    for (const [changed, spec] of [[false, {}], [true, {}], [true, {effects: slot.reconfigure(provider)}],
        [true, {effects: slot.reconfigure([])}], [false, {effects: slot.reconfigure(provider)}]]) {
        dirty = changed;
        state = state.update(spec).state;
        observe();
    }

    class Point extends RangeValue { constructor() { super(); this.point = true; } }
    out.eq = [999999998, 999999999, 1000000000, 1000000001].map(pos => {
        const sets = [0, 1].map(() => RangeSet.of(new Point().range(pos)));
        const marks = [RangeSet.of(new RangeValue().range(0, 1))];
        return [pos, RangeSet.eq([sets[0]], [sets[1]]), RangeSet.eq([sets[0]], [sets[1]], 0, pos - 1),
            RangeSet.eq(marks, [sets[0]]), RangeSet.eq([sets[0]], marks)];
    });

    // Neither decoder needs to allocate a document of this length.
    out.numbers = ['9007199254740991', '9007199254740992', '9007199254740993', '9007199254740995', '9007199254740993e0', '1000000000000000128', '1000000000000000256'].map(token => {
        const change = ChangeSet.fromJSON(JSON.parse(`[${token}]`));
        const sel = EditorSelection.fromJSON(JSON.parse(`{"ranges":[{"anchor":${token},"head":0}],"main":0}`));
        return [token, JSON.stringify(change.toJSON()), JSON.stringify(change.desc.toJSON()), JSON.stringify(sel.toJSON())];
    });

    const labels = ['input.\ud800', 'input.\udc00', 'input.😀', 'input.�', 'input', ''];
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    out.events = [];
    for (const [first, second] of [[0, 4], [1, 0], [2, 1], [3, 0], [5, 0]]) {
        const tr = state.update({annotations: Transaction.userEvent.of(labels[first]), userEvent: labels[second]});
        const value = tr.annotation(Transaction.userEvent);
        out.events.push([units(labels[first]), units(labels[second]), units(value), labels.map(s => [units(s), tr.isUserEvent(s)])]);
    }

    const key = '\ud800', codec = StateField.define({create: () => 0, update: v => v + 1,
        toJSON: v => !v ? undefined : null, fromJSON: v => v === null ? 7 : -1});
    const codecs = {[key]: codec};
    state = EditorState.create({doc: '\udc00', extensions: codec});
    out.optional = [];
    for (let i = 0; i < 2; i++) {
        const wire = JSON.stringify(state.toJSON(codecs));
        const json = JSON.parse(wire);
        out.optional.push([wire, EditorState.fromJSON(json, {extensions: codec}, codecs).field(codec),
            EditorState.fromJSON(json, {}, codecs).field(codec, false) ?? null]);
        state = state.update({}).state;
    }

    // Cross logical child seams containing empty lines, content LF, and lone surrogates.
    const doc = Text.of(Array.from({length: 97}, (_, i) => ['', '\ud800', 'x\ny', '\udc00A', '😀'][i % 5]));
    const seam = doc.line(33).from;
    out.cursors = [];
    for (const [from, to] of [[seam - 3, seam + 8], [seam + 8, seam - 3], [doc.length + 4, seam]]) {
        const cursor = doc.iterRange(from, to);
        const skips = [0, 0, -2, 0, 1, 0, -4, 2, 0, 0, 0];
        const rows = skips.map(skip => { cursor.next(skip); return [cursor.done, cursor.lineBreak,
            Array.from({length: cursor.value.length}, (_, i) => cursor.value.charCodeAt(i))]; });
        out.cursors.push([from, to, skips, rows]);
    }
    console.log(JSON.stringify(out));
} finally { rmSync(root, {recursive: true, force: true}); }
