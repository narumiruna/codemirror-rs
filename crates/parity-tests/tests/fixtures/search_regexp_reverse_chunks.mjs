// Capture with capture_browser_fixture.mjs and the SHA-512-pinned @codemirror/search.
import {EditorState, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {findPrevious, search, SearchQuery, setSearchQuery} from '@codemirror/search';

const rows = [];
const encoder = new TextEncoder();
for (const [name, query, prefix, padding, suffix, wrap, acceptOnce, atStart = false] of [
    ['split scalar with a stateful test', '😀', '', 9999, '', false, true],
    ['split scalar before a distant match', '😀|Z', '', 9998, 'Z', false, false],
    ['split scalar when wrapping', '😀', '', 9999, '', true, true],
    ['cut just before a scalar', '😀', '', 9998, '', false, false],
    ['cut just after a scalar', '😀', '', 10000, '', false, false],
    ['lookbehind can still read the scalar', '(?<=😀)Z|😀', 'Z', 9998, '', false, false],
    ['ten-unit guard rescans', '😀|Z', 'x'.repeat(9) + 'Z', 9989, '', false, false],
    ['eleven-unit guard stops', '😀|Z', 'x'.repeat(10) + 'Z', 9988, '', false, false],
    ['projected CRLF counts once', '😀', '\r\n', 9998, '', false, true],
    ['second window still uses the original cut', '😀', '', 19999, '', false, true],
    ['cut inside the first scalar still widens', '😀', '', 9999, '', false, true, true],
]) {
    const source = `${atStart ? '' : 'lead'}😀${prefix}${'x'.repeat(padding)}${suffix}`;
    const offsets = [0];
    let bytes = 0;
    for (const [part] of source.matchAll(/\r\n|./gsu)) {
        if (part !== '\r\n' && part.length === 2) offsets.push(null);
        offsets.push(bytes += encoder.encode(part).length);
    }
    const byteAt = at => {
        const byte = offsets[at];
        if (byte == null) throw new Error(`unrepresentable position ${at}`);
        return byte;
    };
    const state = EditorState.create({doc: source, selection: {anchor: wrap ? 0 : offsets.length - 1},
        extensions: [search()],
    });
    const calls = [];
    const start = state.update({effects: setSearchQuery.of(new SearchQuery({search: query, regexp: true,
        caseSensitive: true, test(value, _state, from, to) {
            calls.push([value, [byteAt(from), byteAt(to)]]);
            return !acceptOnce || calls.length === 1;
        },
    }))}).state;
    const parent = document.body.appendChild(document.createElement('div'));
    let event = null;
    const view = new EditorView({parent, state: start, dispatchTransactions(transactions, editor) {
        event = transactions[0].annotation(Transaction.userEvent);
        editor.update(transactions);
    }});
    try {
        const handled = findPrevious(view);
        const {anchor, head} = view.state.selection.main;
        rows.push(JSON.stringify({name, query, prefix, padding, suffix, wrap, acceptOnce, atStart, calls,
            handled, selection: [byteAt(anchor), byteAt(head)], event}));
    } finally {
        view.destroy();
        parent.remove();
    }
}
globalThis.nativeSupport = rows;
