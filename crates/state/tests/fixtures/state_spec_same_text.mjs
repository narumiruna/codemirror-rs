// Capture with capture_browser_fixture.mjs and the @codemirror/state pin.
import {EditorState, StateField} from '@codemirror/state';

const doc = 'aé😀zb';
const from = doc.indexOf('é');
const to = doc.indexOf('b');
const head = doc.indexOf('😀');
const replacement = {from, to, insert: doc.slice(from, to)};
const append = {from: doc.length, to: doc.length, insert: '!'};
const encoder = new TextEncoder();
const byteOffset = (source, pos) => encoder.encode(source.slice(0, pos)).length;
const cases = [
    ['identical', [replacement]],
    ['mixed', [replacement, append]],
    ['filter-replacement', [append]],
    ['rejected', [replacement]],
];

const changedCount = StateField.define({
    create: () => 0,
    update: (count, tr) => count + Number(tr.docChanged),
});

globalThis.nativeSupport = cases.map(([id, changes]) => {
    const extensions = [changedCount];
    if (id === 'filter-replacement') {
        extensions.push(EditorState.transactionFilter.of(() => [{changes: replacement}, {}]));
    } else if (id === 'rejected') {
        extensions.push(EditorState.changeFilter.of(() => false));
    }
    const state = EditorState.create({doc, selection: {anchor: head}, extensions});
    const tr = state.update(...changes.map(change => ({changes: change})));
    const next = tr.state;
    const specs = changes.map(({from, to, insert}) => [byteOffset(doc, from), byteOffset(doc, to), insert]);
    return JSON.stringify({id, doc, head: byteOffset(doc, head), specs,
        replacement: [byteOffset(doc, from), byteOffset(doc, to), replacement.insert],
        changes: tr.changes.toJSON(), docChanged: tr.docChanged, next: next.doc.toString(),
        nextHead: byteOffset(next.doc.toString(), next.selection.main.head), changedCount: next.field(changedCount)});
});
