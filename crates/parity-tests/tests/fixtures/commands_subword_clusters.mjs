// Replay with capture_browser_fixture.mjs and the pinned @codemirror/commands package.
import * as commands from '@codemirror/commands';
import {EditorSelection, EditorState, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const cases = [
    {name: 'forward crosses a ZWJ-linked cluster', source: 'x a\u200dbz',
        command: 'cursorSubwordForward', ranges: [[2, 2]]},
    {name: 'backward crosses a ZWJ-linked cluster', source: 'xa\u200db.',
        command: 'cursorSubwordBackward', ranges: [[4, 4]]},
    {name: 'forward extension crosses a ZWJ-linked cluster', source: 'x a\u200dbz',
        command: 'selectSubwordForward', ranges: [[0, 2]]},
    {name: 'backward extension crosses a ZWJ-linked cluster', source: 'xa\u200db.',
        command: 'selectSubwordBackward', ranges: [[5, 4]]},
    {name: 'two carets cross clusters on separate CRLF lines', source: 'éa\u200dbz\r\nx c\u200dd.',
        command: 'cursorSubwordForward', ranges: [[1, 1], [8, 8]], main: 1, separator: '\r\n'},
    {name: 'a ZWJ at a CRLF line end does not consume the break', source: 'xa\u200d\r\nbz',
        command: 'cursorSubwordForward', ranges: [[1, 1]], separator: '\r\n'},
    {name: 'a ZWJ at a lone-CR line end does not consume the break', source: 'xa\u200d\rbz',
        command: 'cursorSubwordForward', ranges: [[1, 1]], separator: '\r'},
];

globalThis.nativeSupport = cases.map(({name, source, command, ranges, main = 0, separator = '\n'}) => {
    let dispatched;
    const view = new EditorView({doc: source, parent: document.body,
        selection: EditorSelection.create(ranges.map(([anchor, head]) => EditorSelection.range(anchor, head)), main),
        extensions: [EditorState.allowMultipleSelections.of(true),
            EditorState.lineSeparator.of(separator),
            EditorView.contentAttributes.of({'aria-label': 'Subword command fixture'})],
        dispatchTransactions(transactions, target) {
            if (dispatched || transactions.length !== 1) throw new Error('expected one command transaction');
            dispatched = transactions[0];
            target.update(transactions);
        },
    });
    try {
        const offsets = state => state.selection.ranges.map(({anchor, head}) => [anchor, head]
            .map(position => encoder.encode(state.sliceDoc(0, position)).length));
        const before = offsets(view.state);
        const handled = commands[command](view);
        if (handled !== !!dispatched || view.state.sliceDoc() !== source) throw new Error(name);
        const events = dispatched ? [{userEvent: dispatched.annotation(Transaction.userEvent),
            scroll: dispatched.scrollIntoView, docChanged: dispatched.docChanged}] : [];
        return JSON.stringify({name, source, command, before, beforeMain: main, handled, events,
            after: offsets(view.state), afterMain: view.state.selection.mainIndex});
    } finally {
        view.destroy();
    }
});
