// Replay with capture_browser_fixture.mjs and the local pinned @codemirror/search archive.
import {findNext, findPrevious, SearchQuery, search, setSearchQuery} from '@codemirror/search';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const rows = [];
for (const [name, source, searchText, direction, at] of [
    ['next cuts a surrogate pair', 'ffi𐐀', 'ﬃ𐐀', 'next', 1],
    ['previous cuts a surrogate pair', '𐐀ffi', '𐐀ﬃ', 'previous', 4],
    ['next cuts before compatibility normalization', 'ffi𝐀', 'ﬃA', 'next', 2],
    ['previous cuts before compatibility normalization', '𝐀ffi', 'Aﬃ', 'previous', 3],
    ['next counts CRLF as one unit', 'ffi\r\n𐐀', 'ﬃ\\n𐐀', 'next', 1],
    ['previous counts CRLF as one unit', '𐐀\r\nffi', '𐐀\\nﬃ', 'previous', 5],
    ['next wrap includes a complete pair', 'ffi\r\n𐐀', 'ﬃ\\n𐐀', 'next', 2],
    ['previous wrap includes a complete pair', '𐐀\r\nffi', '𐐀\\nﬃ', 'previous', 4],
]) {
    const offsets = [0];
    let bytes = 0;
    for (const chunk of source.match(/\r\n|[^]/gu)) {
        if (chunk !== '\r\n' && chunk.length === 2) offsets.push(null);
        offsets.push(bytes += encoder.encode(chunk).length);
    }
    const byte = pos => {
        if (offsets[pos] == null) throw new Error(`Unrepresentable offset ${pos}: ${name}`);
        return offsets[pos];
    };
    const view = new EditorView({
        doc: source, selection: {anchor: at}, parent: document.body, extensions: [search()],
    });
    try {
        const query = new SearchQuery({search: searchText, caseSensitive: true});
        view.dispatch({effects: setSearchQuery.of(query)});
        const cursor = query.getCursor(view.state).next();
        if (cursor.done || cursor.value.from !== 0 || cursor.value.to !== view.state.doc.length) {
            throw new Error(`The unrestricted query must match the full text: ${name}`);
        }
        const handled = (direction === 'next' ? findNext : findPrevious)(view);
        const {anchor, head} = view.state.selection.main;
        rows.push({name, source, query: searchText, direction, at: byte(at), handled,
            selection: [byte(anchor), byte(head)]});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
