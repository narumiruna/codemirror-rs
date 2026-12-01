import {ChangeSet} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

function block({from, top}) {
    return {from, top};
}

function snapshot({value: {range, xMargin, yMargin}}) {
    return {anchor: range.head, x: xMargin, lineOffset: yMargin};
}

const doc = Array(16).fill('long line '.repeat(8).trimEnd()).join('\n');
const view = new EditorView({
    doc,
    parent: document.body,
    extensions: EditorView.theme({
        '.cm-scroller': {width: '160px', height: '80px'},
        '.cm-content': {font: '16px/20px monospace'},
    }),
});
try {
    // Flush layout before taking measurements, including after moving the scroller.
    view.lineBlockAtHeight(0);
    view.scrollDOM.scrollLeft = 17;
    view.scrollDOM.scrollTop = 101;
    view.lineBlockAtHeight(0);
    const paddingTop = view.documentPadding.top;
    const offset = {x: view.scrollDOM.scrollLeft, y: view.scrollDOM.scrollTop};
    const probe = block(view.lineBlockAtHeight(offset.y + 12 - paddingTop));
    const viewportFrom = view.viewport.from;
    const firstViewportBlock = block(view.viewportLineBlocks[0]);
    const effect = view.scrollSnapshot();
    const input = snapshot(effect);
    if (input.anchor <= 1 || !input.x || !input.lineOffset) {
        throw new Error('expected a snapshot with a late anchor and nonzero offsets');
    }
    const cases = [
        ['same document', doc.length],
        ['ends at anchor', input.anchor],
        ['shorter document', input.anchor - 1],
        ['empty document', 0],
    ].map(([name, length]) => ({name, length, mapped: snapshot(effect.map(ChangeSet.empty(length)))}));
    globalThis.nativeSupport = [JSON.stringify({
        doc, geometry: {offset, paddingTop, viewportFrom, firstViewportBlock}, probe, input, cases,
    })];
} finally {
    view.destroy();
}
