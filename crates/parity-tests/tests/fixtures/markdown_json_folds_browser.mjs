// Capture with capture_browser_fixture.mjs and the lang-json and lang-markdown packages.
import {EditorView} from '@codemirror/view';
import {LanguageSupport, foldable, foldInside, foldNodeProp} from '@codemirror/language';
import {json, jsonLanguage} from '@codemirror/lang-json';
import {markdown} from '@codemirror/lang-markdown';

const encoder = new TextEncoder();
const stock = json();
const configured = new LanguageSupport(jsonLanguage.configure({props: [foldNodeProp.add({
    Array(node) {
        const range = foldInside(node);
        return range ? {from: range.from + 1, to: range.to} : null;
    },
})]}));
const rows = [];
for (const [kind, prefix] of [['plain', ''], ['quoted', '> ']]) {
    const source = '前 😀\r\n\r\n' + ['```json', '[ ', ' {"猫": { ', '   "k": "💡"', '  }}', ']', '```']
        .map(line => prefix + line).join('\r\n');
    for (const [parser, support] of [['stock', stock], ['configured', configured]]) {
        const host = markdown({codeLanguages: name => name === 'json' ? support.language : null});
        const view = new EditorView({doc: source, parent: document.body, extensions: [host]});
        try {
            const retained = view.state;
            const from = retained.doc.toString().indexOf('💡');
            view.dispatch({changes: {from, to: from + '💡'.length, insert: '月'}});
            const edited = source.replace('💡', '月');
            function snapshot(state, raw) {
                const offsets = [0];
                let bytes = 0;
                for (const ch of raw.match(/\r\n|[^]/gu)) {
                    bytes += encoder.encode(ch).length;
                    if (ch.length === 2 && ch !== '\r\n') offsets.push(null);
                    offsets.push(bytes);
                }
                return [3, 4, 5, 6, 7, 8].map(number => {
                    const line = state.doc.line(number);
                    const fold = foldable(state, line.from, line.to);
                    return [[offsets[line.from], offsets[line.to]], fold ? [offsets[fold.from], offsets[fold.to]] : null];
                });
            }
            rows.push(JSON.stringify({kind, parser, source, edited,
                before: snapshot(retained, source), after: snapshot(view.state, edited)}));
        } finally {
            view.destroy();
        }
    }
}
globalThis.nativeSupport = rows;
