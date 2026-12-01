import {ChangeSet, EditorSelection} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

function target({range, x, y, xMargin, yMargin}) {
    return {range: [range.anchor, range.head], x, y, xMargin, yMargin};
}

const doc = 'abcd';
const options = {x: 'center', y: 'end', xMargin: 3, yMargin: 9};
const rows = [];
for (const [name, anchor, head] of [
    ['in-bounds range', 1, 3],
    ['end of document', 4, 4],
    ['oversized cursor', 8, 8],
    ['oversized backward range', 8, 2],
]) {
    const reveals = [];
    const view = new EditorView({
        doc,
        parent: document.body,
        extensions: EditorView.scrollHandler.of((_, range, scrollOptions) => {
            reveals.push(target({...scrollOptions, range}));
            return true;
        }),
    });
    try {
        const effect = EditorView.scrollIntoView(EditorSelection.range(anchor, head), options);
        const mapped = effect.map(ChangeSet.empty(view.state.doc.length));
        view.dispatch({effects: mapped});
        // Flush the requested reveal through a public layout query. The scroll
        // handler intercepts it, so the fixture does not use any scroll offsets.
        view.lineBlockAtHeight(0);
        rows.push(JSON.stringify({name, doc, input: target(effect.value), mapped: target(mapped.value), reveals}));
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows;
