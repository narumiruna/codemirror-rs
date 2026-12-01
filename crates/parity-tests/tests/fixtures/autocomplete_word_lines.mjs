// Capture with capture_browser_fixture.mjs against the pinned state, view, and autocomplete.
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {CompletionContext, completeAnyWord} from '@codemirror/autocomplete';

const doc = 'écho\rélan\r\nétoile élan', wordChars = '\r\n';
const utf8 = new TextEncoder(), rows = [];
for (const separator of [null, '\r\n']) {
    const view = new EditorView({doc, parent: document.body, extensions: [
        ...(separator === null ? [] : [EditorState.lineSeparator.of(separator)]),
        EditorState.languageData.of(() => [{wordChars}]),
    ]});
    try {
        // Map state positions to native byte positions in the original text.
        const ends = separator === null ? /\r\n?|\n/gu : /\r\n/gu;
        const starts = [0, ...Array.from(doc.matchAll(ends), m => m.index + m[0].length)];
        const byte = pos => {
            const line = view.state.doc.lineAt(pos);
            return utf8.encode(doc.slice(0, starts[line.number - 1] + pos - line.from)).length;
        };
        for (const [name, before, explicit] of [
            ['after-lone-cr', 'écho\ré', false],
            ['at-line-start', 'écho\r', false],
            ['explicit-at-line-start', 'écho\r', true],
            ['after-crlf', 'écho\rélan\r\né', false],
        ]) {
            const pos = view.state.toText(before).length;
            const result = completeAnyWord(new CompletionContext(view.state, pos, explicit, view));
            rows.push({name, doc, separator, wordChars, explicit, caret: byte(pos),
                result: result ? [byte(result.from), result.options.map(({type, label}) => [type, label])] : null});
        }
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
