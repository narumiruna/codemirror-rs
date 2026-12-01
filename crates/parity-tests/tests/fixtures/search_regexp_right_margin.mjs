// Capture with capture_browser_fixture.mjs and the pinned @codemirror/search archives.
// Use UTF-16 positions for the viewport and UTF-8 byte offsets in the output.
import {EditorState} from '@codemirror/state';
import {EditorView, ViewPlugin} from '@codemirror/view';
import {openSearchPanel, RegExpCursor, search, SearchQuery, setSearchQuery} from '@codemirror/search';

const cases = [
    {id: 'cut before pair', padding: 249},
    {id: 'cut inside pair'},
    {id: 'cut after pair', padding: 247, select: true},
    {id: 'bounded lookahead chooses the other capture', pattern: '(é)(?=😀)|(é)'},
    {id: 'anchor does not treat the split as earlier end', pattern: '(é)$|(é)'},
    {id: 'lookahead sees the high surrogate', pattern: '(?<=x)(é)(?=\\uD83D)'},
    {id: 'default CRLF counts once', gap: '\r\n', padding: 247},
    {id: 'explicit CRLF counts once', gap: '\r\n', padding: 247, explicit: true},
    {id: 'whole word sees a half rather than a letter', tail: '𐐀', pattern: '(é)', wholeWord: true},
    {id: 'configured word rule sees the high surrogate', pattern: '(é)', wholeWord: true, wordChars: '😁'},
    {id: 'split match is not a complete scalar', pattern: '(é.)'},
    {id: 'split capture is not a complete scalar', pattern: '(é)(?=(.))'},
    {id: 'callback rejection', reject: true},
    {id: 'multiline control at a split edge', pattern: '(é)|\\n'},
    {id: 'unbounded linear control at a split edge', pattern: '(é)+'},
];
const encoder = new TextEncoder();
globalThis.nativeSupport = cases.map(({id, padding = 248, gap = '', tail = '😀',
    pattern = '(é😀)|(é)', explicit = false, select = false, wholeWord = false,
    wordChars = '', reject = false}) => {
    const prefix = '🦀';
    const beforeMatch = prefix + gap + 'x'.repeat(padding - 1) + (wholeWord ? ' ' : 'x');
    const doc = beforeMatch + 'é' + tail + '!';
    const from = beforeMatch.replaceAll('\r\n', '\n').length;
    const selection = select ? {anchor: from, head: from + 1 + tail.length} : {anchor: 0};
    const extensions = search();
    const view = new EditorView({doc, selection, extensions: [extensions,
        explicit ? EditorState.lineSeparator.of('\r\n') : [],
        EditorState.languageData.of(() => [{wordChars}]),
    ], parent: document.body});
    const visible = [0, prefix.length];
    Object.defineProperty(view, 'visibleRanges', {value: [{from: visible[0], to: visible[1]}]});
    try {
        const byte = pos => {
            const text = view.state.doc.sliceString(0, pos, '\r\n');
            if (!text.isWellFormed()) throw new Error(`${id}: split scalar at ${pos}`);
            return encoder.encode(text).length;
        };
        const end = Math.min(view.state.doc.length, visible[1] + 250);
        const matches = new Map(Array.from(new RegExpCursor(view.state.doc, pattern, {}, 0, end),
            ({from, match}) => [from, Array.from(match)]));
        let partial = 0;
        const visits = [];
        const query = new SearchQuery({search: pattern, regexp: true, caseSensitive: true, wholeWord,
            test(text, _state, from, to) {
                const captures = matches.get(from);
                if (captures[0] !== text) throw new Error(`${id}: wrong candidate`);
                // Count candidates that cannot be returned as native UTF-8.
                if (captures.some(part => part !== undefined && !part.isWellFormed())) {
                    partial++;
                    return false;
                }
                visits.push([byte(from), byte(to), captures]);
                return !reject;
            },
        });
        if (!query.valid) throw new Error(`${id}: invalid pinned query`);
        openSearchPanel(view);
        view.dispatch({effects: setSearchQuery.of(query)});
        const plugin = extensions.find(ext => ext.inner instanceof ViewPlugin).inner;
        const marks = [];
        for (const cursor = view.plugin(plugin).decorations.iter(); cursor.value; cursor.next()) {
            marks.push([byte(cursor.from), byte(cursor.to), cursor.value.spec.class]);
        }
        return JSON.stringify({id, doc, pattern, explicit, wholeWord, wordChars, reject,
            selection: [byte(selection.anchor), byte(selection.head ?? selection.anchor)],
            visible: visible.map(byte), partial, expected: {visits, marks}});
    } finally {
        view.destroy();
    }
});
