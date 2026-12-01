import {blockUncomment} from '@codemirror/commands';
import {EditorSelection, EditorState, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

// The editor uses default logical lines. All original breaks are CRLF, so
// serialize the logical positions with CRLF to recover the native byte offsets.
const utf8 = new TextEncoder();
const separator = '\r\n';
const byteAt = (doc, pos) => utf8.encode(doc.sliceString(0, pos, separator)).length;
const snapshot = ({doc, selection}) => ({main: selection.mainIndex,
    ranges: selection.ranges.map(({anchor, head}) => [byteAt(doc, anchor), byteAt(doc, head)])});
const block = {open: '/*', close: '*/'};
const rows = [];
for (const [markerEnd, reversed] of [[49, false], [50, true], [51, false]]) {
    const name = `opening marker ends at unit ${markerEnd}`;
    const source = ' '.repeat(markerEnd - block.open.length) + block.open + separator + '😀' + 'x'.repeat(55) + block.close;
    const {doc} = EditorState.create({doc: source});
    const selection = reversed ? EditorSelection.single(doc.length, 0) : EditorSelection.single(0, doc.length);
    const view = new EditorView({state: EditorState.create({doc, selection,
        extensions: EditorState.languageData.of(() => [{commentTokens: {block}}])}), parent: document.body});
    try {
        const before = snapshot(view.state);
        let transaction;
        const handled = blockUncomment({state: view.state, dispatch(tr) {
            if (transaction) throw new Error(`${name}: unexpected second dispatch`);
            transaction = tr;
            view.dispatch(tr);
        }});
        if (handled !== Boolean(transaction)) throw new Error(`${name}: dispatch does not match return value`);
        const row = {name, command: 'blockUncomment', block, source, before, handled};
        if (transaction) {
            const edits = [];
            transaction.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                edits.push([byteAt(doc, from), byteAt(doc, to), insert.sliceString(0, insert.length, separator)]);
            });
            const {doc: result} = view.state;
            Object.assign(row, {edits, text: result.sliceString(0, result.length, separator), after: snapshot(view.state),
                explicitSelection: transaction.selection !== undefined,
                event: transaction.annotation(Transaction.userEvent) ?? null, scroll: transaction.scrollIntoView});
        }
        rows.push(JSON.stringify(row));
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows;
