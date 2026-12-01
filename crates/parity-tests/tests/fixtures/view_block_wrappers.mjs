// Replay with capture_browser_fixture.mjs and @codemirror/view.
import {EditorState, StateField} from '@codemirror/state';
import {BlockWrapper, Decoration, EditorView, WidgetType} from '@codemirror/view';

const doc = 'éa\r\n😀b\r\ncc\r\ndd\r\nend';
const encoder = new TextEncoder();
const byte = (state, offset) => encoder.encode(state.sliceDoc(0, offset)).length;
const definitions = [
    [
        ['short', 'div', 25, 0, 3],
        ['long', 'div', 25, 0, 9],
        ['high', 'section', 170, 3, 6],
        ['low', 'div', -10, 7, 12],
        ['empty', 'div', null, 10, 10],
    ],
    [['outer-set', 'article', 0, 3, 10]],
];
const spec = ([id, tagName, rank]) => ({tagName, rank, attributes: {'data-wrapper': id}});
const fields = definitions.map(set => StateField.define({
    create: () => BlockWrapper.set(set.map(row => BlockWrapper.create(spec(row)).range(row[3], row[4]))),
    update: (set, transaction) => set.map(transaction.changes),
    provide: field => EditorView.blockWrappers.from(field),
}));

class Block extends WidgetType {
    toDOM() {
        const element = document.createElement('div');
        element.dataset.widget = 'block';
        return element;
    }
}
const widget = StateField.define({
    create: () => Decoration.set(Decoration.widget({widget: new Block(), block: true}).range(7)),
    update: (set, transaction) => set.map(transaction.changes),
    provide: field => EditorView.decorations.from(field),
});

const view = new EditorView({doc, parent: document.body,
    extensions: [EditorState.lineSeparator.of('\r\n'), fields, widget]});
const rows = [{doc, sets: definitions.map(set => set.map(row => {
    const wrapper = BlockWrapper.create(spec(row));
    return {attributes: wrapper.attributes, tag: wrapper.tagName, inputRank: row[2], rank: wrapper.rank,
        from: byte(view.state, row[3]), to: byte(view.state, row[4])};
}))}];

function snapshot(name, change = null) {
    let edit = null;
    if (change) {
        edit = {from: byte(view.state, change.from), to: byte(view.state, change.to), insert: change.insert};
        view.dispatch({changes: change});
    }
    const blocks = Array.from(view.contentDOM.querySelectorAll('.cm-line, [data-widget]'), node => {
        const wrappers = [];
        for (let parent = node.parentElement; parent !== view.contentDOM; parent = parent.parentElement)
            wrappers.unshift({tag: parent.localName, attributes: {'data-wrapper': parent.dataset.wrapper}});
        return {at: byte(view.state, view.posAtDOM(node)), widget: node.dataset.widget ?? null, wrappers};
    });
    rows.push({name, edit, doc: view.state.sliceDoc(), blocks,
        sets: fields.map(field => {
            const ranges = [];
            for (const cursor = view.state.field(field).iter(); cursor.value; cursor.next())
                ranges.push([cursor.value.attributes['data-wrapper'], byte(view.state, cursor.from), byte(view.state, cursor.to)]);
            return ranges;
        })});
}

snapshot('initial');
snapshot('insert at a shared start and end', {from: 3, to: 3, insert: '漢\r\n'});
snapshot('delete through a wrapper end', {from: 8, to: 12, insert: ''});
view.destroy();
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
