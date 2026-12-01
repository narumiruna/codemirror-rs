// Replay with capture_browser_fixture.mjs, @codemirror/search, and the local pins.
import {EditorState, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {SearchQuery, findPrevious, search, setSearchQuery} from '@codemirror/search';

const cases = [
    {id: 'widen before testing the scalar', pattern: '😀|\\r', acceptOnce: true},
    {id: 'widen after wrapping', pattern: '😀|\\r', acceptOnce: true, wrap: true},
    {id: 'widen twice with the same logical cut', pattern: '😀|\\r', acceptOnce: true, padding: 19999},
    {id: 'line projection preserves the cut', pattern: '😀|\\r', acceptOnce: true, after: '\r\n', padding: 9998},
    {id: 'skip the scalar before a distant match', pattern: '😀|Q|\\r', padding: 9998, suffix: 'Q'},
    {id: 'lookbehind cannot see the full scalar', pattern: '(?<=😀x{10})Z|Q|\\r',
        after: 'xxxxxxxxxxZ', padding: 9987, suffix: 'Q'},
    {id: 'lookbehind sees one unit at the start', pattern: '(?<=^.x{10})Z|\\r',
        after: 'xxxxxxxxxxZ', padding: 9988},
    {id: 'guard widens at ten logical units', pattern: '(?<=^.x{9})Z|\\r',
        after: 'xxxxxxxxxZ', padding: 9989},
    {id: 'empty match still moves forward', pattern: '(?=Q)|\\r', padding: 9997, suffix: 'Q😀'},
    {id: 'a cut before the scalar still tests it first', pattern: '😀|\\r', acceptOnce: true, padding: 9998},
];
const encoder = new TextEncoder();
const rows = [];
for (const {id, pattern, after = '', padding = 9999, suffix = '', acceptOnce = false, wrap = false} of cases) {
    const source = `lead😀${after}${'x'.repeat(padding)}${suffix}`;
    const offsets = [0];
    let bytes = 0;
    for (const [part] of source.matchAll(/\r\n|./gsu)) {
        if (part !== '\r\n' && part.length === 2) offsets.push(null);
        offsets.push(bytes += encoder.encode(part).length);
    }
    const byteAt = pos => {
        if (offsets[pos] == null) throw new Error(`Unrepresentable position ${pos} in ${id}`);
        return offsets[pos];
    };
    const calls = [];
    const state = EditorState.create({doc: source, selection: {anchor: wrap ? 0 : offsets.length - 1}, extensions: search()});
    const query = new SearchQuery({search: pattern, regexp: true, caseSensitive: true,
        test(value, _state, from, to) {
            calls.push([value, byteAt(from), byteAt(to)]);
            return !acceptOnce || calls.length === 1;
        },
    });
    if (!query.valid) throw new Error(`Invalid query in ${id}`);
    const parent = document.body.appendChild(document.createElement('div'));
    let event = null;
    const view = new EditorView({parent, state: state.update({effects: setSearchQuery.of(query)}).state,
        dispatchTransactions(transactions, editor) {
            event = transactions[0].annotation(Transaction.userEvent);
            editor.update(transactions);
        },
    });
    try {
        const handled = findPrevious(view);
        const {anchor, head} = view.state.selection.main;
        rows.push(JSON.stringify({id, pattern, after, padding, suffix, acceptOnce, wrap, calls,
            handled, selection: [byteAt(anchor), byteAt(head)], event}));
    } finally {
        view.destroy();
        parent.remove();
    }
}
globalThis.nativeSupport = rows;
