// Replay with capture_browser_fixture.mjs, @codemirror/search, and the local pins.
import {EditorState, StateEffect} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {SearchQuery, getSearchQuery, openSearchPanel, search, setSearchQuery} from '@codemirror/search';

const cases = [
    {id: 'explicit LF retains a content CR', source: '🦀é\r\nβ', separator: '\n'},
    {id: 'literal query retains both bytes', source: '🦀é\r\nβ', separator: '\n', literal: true},
    {id: 'exactly 100 units includes a content CR', source: '🦀' + 'x'.repeat(95) + '\r\nβ', separator: '\n'},
    {id: '101 units retains the fallback', source: '🦀' + 'x'.repeat(96) + '\r\nβ', separator: '\n'},
    {id: 'default CRLF is one logical unit', source: '🦀' + 'x'.repeat(96) + '\r\nβ'},
    {id: 'explicit CRLF is one logical unit but renders as two',
        source: '🦀' + 'x'.repeat(96) + '\r\nβ', separator: '\r\n'},
    {id: 'explicit LF without content CR', source: '🦀é\nβ', separator: '\n'},
];

function query(state) {
    const {search, replace, literal} = getSearchQuery(state);
    return {search, replace, literal};
}

const rows = [];
for (const {id, source, separator = null, literal = false} of cases) {
    const base = EditorState.create({doc: source,
        extensions: separator === null ? [] : EditorState.lineSeparator.of(separator)});
    const plain = base.update({selection: {anchor: base.doc.length, head: 0}}).state;
    const installed = plain.update({effects: StateEffect.appendConfig.of(search({literal}))}).state;
    const view = new EditorView({parent: document.body, state: installed});
    try {
        // Opening from a closed panel replaces the stored query only when
        // the selection can seed a new query.
        view.dispatch({effects: setSearchQuery.of(new SearchQuery({search: 'stored', replace: 'keep', literal}))});
        openSearchPanel(view);
        rows.push({id, source, separator, literal, derived: query(plain),
            installed: query(installed), opened: query(view.state)});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
