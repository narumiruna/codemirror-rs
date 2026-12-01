// Capture with capture_browser_fixture.mjs, the pinned @codemirror/search archives,
// and headless Chromium. Viewport positions count UTF-16 units, while output uses bytes.
import {EditorState} from '@codemirror/state';
import {EditorView, ViewPlugin} from '@codemirror/view';
import {openSearchPanel, search, SearchQuery, setSearchQuery} from '@codemirror/search';

const cases = [
    {id: 'cut splits the pair', padding: 249},
    {id: 'cut keeps the complete selected pair', padding: 248, selection: [0, 2]},
    {id: 'cut follows the pair', padding: 250},
    {id: 'default CRLF counts as one unit', prefix: '😀\r\n', padding: 248},
    {id: 'lookbehind still sees the original line', prefix: '🦀\r\n😀é', padding: 248,
        pattern: '(?<=😀)(é)|(😀)', explicit: true},
];
const encoder = new TextEncoder();
globalThis.nativeSupport = cases.map(({id, prefix = '😀', padding, selection = [0, 0],
    pattern = '(😀)', explicit = false}) => {
    const before = prefix + 'x'.repeat(padding);
    const doc = before + 'é😀';
    const visible = [before.replaceAll('\r\n', '\n').length, doc.replaceAll('\r\n', '\n').length];
    const extensions = search();
    const view = new EditorView({doc, selection: {anchor: selection[0], head: selection[1]},
        extensions: [extensions, explicit ? EditorState.lineSeparator.of('\r\n') : []], parent: document.body});
    Object.defineProperty(view, 'visibleRanges', {value: [{from: visible[0], to: visible[1]}]});
    try {
        const byte = pos => {
            const prefix = view.state.doc.sliceString(0, pos, '\r\n');
            if (!prefix.isWellFormed()) throw new Error(`${id}: split scalar at ${pos}`);
            return encoder.encode(prefix).length;
        };
        const visits = [];
        const query = new SearchQuery({search: pattern, regexp: true, caseSensitive: true, test(text, _state, from, to) {
            visits.push([byte(from), byte(to), text]);
            return true;
        }});
        if (!query.valid) throw new Error(`${id}: invalid pinned query`);
        openSearchPanel(view);
        view.dispatch({effects: setSearchQuery.of(query)});
        const plugin = extensions.find(ext => ext.inner instanceof ViewPlugin).inner;
        const marks = [];
        for (const cursor = view.plugin(plugin).decorations.iter(); cursor.value; cursor.next()) {
            marks.push([byte(cursor.from), byte(cursor.to), cursor.value.spec.class]);
        }
        return JSON.stringify({id, prefix, padding, pattern, explicit, selection: selection.map(byte),
            visible: visible.map(byte), expected: {visits, marks}});
    } finally {
        view.destroy();
    }
});
