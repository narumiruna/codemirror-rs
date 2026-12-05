// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
import {HighlightStyle, StreamLanguage, highlightingFor, syntaxHighlighting} from '@codemirror/language';
import {Compartment, Prec} from '@codemirror/state';
import {oneDarkHighlightStyle} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';
import {tags} from '@lezer/highlight';

const tokens = new Map([
    ['link', ['link']],
    ['strike', ['strikethrough']],
    ['both', ['link', 'strikethrough']],
    ['word', ['keyword']],
]);
const doc = [...tokens.keys()].join('\n');
const language = StreamLanguage.define({token(stream) {
    stream.skipToEnd();
    return tokens.get(stream.current()).join(' ');
}});
const custom = syntaxHighlighting(HighlightStyle.define([{
    tag: [tags.link, tags.strikethrough, tags.keyword],
    textDecorationStyle: 'wavy', textDecorationColor: '#2468ac', textDecorationThickness: '3px',
    fontStyle: 'italic',
}]));
const ink = syntaxHighlighting(HighlightStyle.define([{
    tag: [tags.link, tags.strikethrough, tags.keyword], color: '#135724', textDecorationThickness: '5px',
}]));
const stock = syntaxHighlighting(oneDarkHighlightStyle);
const layers = {custom, customHigh: Prec.high(custom), ink: Prec.highest(ink), stock};
const slot = new Compartment();
const view = new EditorView({doc, parent: document.body, extensions: [
    language.extension, EditorView.theme({'.cm-line': {color: '#102030'}}), slot.of([]),
]});
const rows = [];
try {
    for (const [name, applied] of [
        ['custom-only', ['custom']],
        ['stock-first', ['stock', 'custom']],
        ['higher-foreground-and-thickness', ['stock', 'custom', 'ink']],
        ['custom-first', ['custom', 'stock']],
        ['custom-high', ['stock', 'customHigh']],
        ['custom-removed', ['stock']],
        ['stock-restored-with-custom', ['stock', 'custom']],
        ['stock-removed', ['custom']],
        ['all-removed', []],
    ]) {
        view.dispatch({effects: slot.reconfigure(applied.map(layer => layers[layer]))});
        if (view.state.doc.toString() !== doc) throw new Error(`Document changed: ${name}`);
        const results = [...view.contentDOM.querySelectorAll('.cm-line')].map(line => {
            const token = line.textContent;
            const names = tokens.get(token);
            const classes = [...new Set((highlightingFor(view.state, names.map(name => tags[name])) ?? '').split(' ').filter(Boolean))];
            const span = line.firstElementChild;
            if (line.childNodes.length !== 1 || (classes.length
                ? span?.tagName !== 'SPAN' || span.children.length || span.classList.length !== classes.length ||
                    !classes.every(value => span.classList.contains(value))
                : span !== null)) {
                throw new Error(`${name}: expected a single unnested span or plain text: ${line.outerHTML}`);
            }
            const css = getComputedStyle(span ?? line);
            return {token, line: css.textDecorationLine, style: css.textDecorationStyle,
                color: css.textDecorationColor, thickness: css.textDecorationThickness,
                foreground: css.color, italic: css.fontStyle === 'italic'};
        });
        if (results.map(result => result.token).join('\n') !== doc) throw new Error(`Missing token: ${name}`);
        rows.push({name, applied, results});
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
