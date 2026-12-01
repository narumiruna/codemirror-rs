// Capture with capture_browser_fixture.mjs and the verified @codemirror/search archives.
import {EditorState} from '@codemirror/state';
import {EditorView, ViewPlugin} from '@codemirror/view';
import {openSearchPanel, search, SearchQuery, setSearchQuery} from '@codemirror/search';

const cases = [
    ['left margin splits a pair', '𝐚𝐛c abc', 'abc', [4, 9]],
    ['right margin splits a pair', 'cba c𝐛𝐚', 'cba', [0, 5]],
    ['left margin keeps a complete pair', '𝐚bc', 'abc', [3, 4], {selection: [0, 4]}],
    ['right margin keeps a complete pair', 'cb𝐚', 'cba', [0, 1]],
    ['default CRLF counts as one unit in the left margin', '𝐚\r\n𝐛c', 'a\nbc', [5, 6]],
    ['explicit CRLF counts as one unit in the right margin', 'c𝐛\r\n𝐚', 'cb\na', [0, 1], {explicit: true}],
];
const encoder = new TextEncoder();
globalThis.nativeSupport = cases.map(([id, doc, query, visible, options = {}]) => {
    const {selection = [0, 0], explicit = false} = options;
    const extensions = search();
    const view = new EditorView({doc, selection: {anchor: selection[0], head: selection[1]},
        extensions: [extensions, explicit ? EditorState.lineSeparator.of('\r\n') : []], parent: document.body});
    // Use fixed geometry so the same range can be supplied to the native host.
    Object.defineProperty(view, 'visibleRanges', {value: [{from: visible[0], to: visible[1]}]});
    try {
        const byte = pos => {
            const prefix = view.state.doc.sliceString(0, pos);
            return encoder.encode(doc.includes('\r\n') ? prefix.replaceAll('\n', '\r\n') : prefix).length;
        };
        const visits = [];
        openSearchPanel(view);
        view.dispatch({effects: setSearchQuery.of(new SearchQuery({search: query, test(_text, _state, from, to) {
            visits.push([byte(from), byte(to)]);
            return true;
        }}))});
        const plugin = extensions.find(ext => ext.inner instanceof ViewPlugin).inner;
        const marks = [];
        for (const cursor = view.plugin(plugin).decorations.iter(); cursor.value; cursor.next()) {
            marks.push([byte(cursor.from), byte(cursor.to), cursor.value.spec.class]);
        }
        return JSON.stringify({id, doc, query, explicit, selection: selection.map(byte), visible: visible.map(byte),
            expected: {visits, marks}});
    } finally {
        view.destroy();
    }
});
