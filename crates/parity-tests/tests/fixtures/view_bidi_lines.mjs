// Replay with capture_browser_fixture.mjs and the pinned @codemirror/view archives.
import {EditorState} from '@codemirror/state';
import {Decoration, Direction, EditorView} from '@codemirror/view';

const mixed = 'A אב\r😀12\r\nZ גד';
const cases = [
    {name: 'default mixed breaks', source: mixed, separator: null},
    {name: 'explicit CRLF keeps lone CR', source: mixed, separator: '\r\n'},
    {name: 'default LF control', source: mixed.replaceAll(/\r\n?/g, '\n'), separator: null},
    {name: 'empty line between breaks', source: mixed.replace('\r😀', '\r\r\n😀'), separator: null},
];
const encoder = new TextEncoder();

globalThis.nativeSupport = cases.map(({name, source, separator}) => {
    const extensions = separator === null ? [] : [EditorState.lineSeparator.of(separator)];
    const rawStarts = [0, ...Array.from(source.matchAll(separator === null ? /\r\n?|\n/g : /\r\n/g),
        match => match.index + match[0].length)];
    const state = EditorState.create({doc: source, extensions});
    const position = raw => {
        const index = rawStarts.findLastIndex(start => start <= raw);
        return state.doc.line(index + 1).from + raw - rawStarts[index];
    };
    const marks = [
        [source.indexOf('א'), source.length, Direction.RTL],
        [source.indexOf('12'), source.indexOf('12') + 2, Direction.LTR],
    ];
    const isolates = Decoration.set(marks.map(([from, to, direction]) =>
        Decoration.mark({bidiIsolate: direction}).range(position(from), position(to))));
    const view = new EditorView({state: EditorState.create({doc: state.doc,
        extensions: [...extensions, EditorView.bidiIsolatedRanges.of(isolates)]}), parent: document.body});
    const bytes = (text, end) => encoder.encode(text.slice(0, end)).length;
    try {
        const lines = rawStarts.map((rawStart, index) => {
            const line = state.doc.line(index + 1);
            if (source.slice(rawStart, rawStart + line.length) !== line.text) {
                throw new Error(`Source line does not match editor line in ${name}`);
            }
            return {
                range: [bytes(source, rawStart), bytes(source, rawStart + line.length)],
                spans: view.bidiSpans(line).map(({from, to, level}) =>
                    [bytes(line.text, from), bytes(line.text, to), level]),
            };
        });
        return JSON.stringify({name, source, separator,
            marks: marks.map(([from, to, direction]) => [bytes(source, from), bytes(source, to), direction]),
            lines});
    } finally {
        view.destroy();
    }
});
