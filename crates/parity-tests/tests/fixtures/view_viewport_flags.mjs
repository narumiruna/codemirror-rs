// Replay with capture_browser_fixture.mjs and the pinned @codemirror/view archives.
import {EditorState, StateEffect, StateField} from '@codemirror/state';
import {Decoration, EditorView} from '@codemirror/view';

const gap = '-'.repeat(24);
const doc = `😀ab${gap}middle${'~'.repeat(24)}`;
const setGap = StateEffect.define();
const gapWidth = StateField.define({
    create: () => 0,
    update(width, tr) {
        for (const effect of tr.effects) {
            if (effect.is(setGap)) width = effect.value;
        }
        return width;
    },
});
const replace = Decoration.replace({});
const hidden = EditorView.decorations.compute(['doc', gapWidth], state => {
    const text = state.doc.toString();
    const ranges = [];
    const width = state.field(gapWidth);
    if (width) {
        const start = text.indexOf(gap);
        ranges.push(replace.range(start + gap.length - width, start + gap.length));
    }
    ranges.push(replace.range(text.indexOf('~'), text.length));
    return Decoration.set(ranges);
});
let flags = null;
const listener = EditorView.updateListener.of(update => {
    flags = [update.viewportChanged, update.viewportMoved];
});
const state = EditorState.create({doc, extensions: [gapWidth, hidden, listener]});
const view = new EditorView({state, parent: document.body});
const encoder = new TextEncoder();
const records = [];
const text = () => view.state.doc.toString();
function record(step, spec) {
    if (spec) view.dispatch(spec);
    const doc = text();
    const byte = pos => encoder.encode(doc.slice(0, pos)).length;
    const range = ({from, to}) => [byte(from), byte(to)];
    records.push(JSON.stringify({
        step, doc, interval: range(view.viewport), visible: view.visibleRanges.map(range), flags,
    }));
}

record('initial');
record('grow hidden tail', {changes: {from: text().indexOf('~') + 4, insert: '界'}});
record('insert at visible start', {changes: {from: 0, insert: '🧭'}});
record('insert at visible end', {changes: {from: text().indexOf('~'), insert: '!'}});
record('split visible range', {effects: setGap.of(gap.length)});
record('move one visible edge', {effects: setGap.of(gap.length + 1)});
const start = text().indexOf(gap);
record('join by deleting gap', {
    changes: {from: start - 1, to: start + gap.length},
    effects: setGap.of(0),
});
record('selection only', {selection: {anchor: 4}});
view.destroy();
globalThis.nativeSupport = records;
