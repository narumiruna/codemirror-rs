// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
import {Compartment, EditorSelection, Prec} from '@codemirror/state';
import {oneDark, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, drawSelection} from '@codemirror/view';

const focused = '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground';
const layers = {
    dark: EditorView.theme({}, {dark: true}),
    stock: oneDarkTheme,
    combined: oneDark,
    general: Prec.high(EditorView.theme({'.cm-selectionBackground': {backgroundColor: '#126846'}})),
    focus: EditorView.theme({[focused]: {backgroundColor: '#34567880'}}),
    clear: EditorView.theme({[focused]: {backgroundColor: 'transparent'}}),
};
const paint = new Compartment(), draw = new Compartment();
const drawing = drawSelection({cursorBlinkRate: 0});
const doc = 'one dark';
const selection = EditorSelection.single(0, 3);
const view = new EditorView({
    doc, selection, parent: document.body, extensions: [paint.of([]), draw.of(drawing)],
});

function rgba(css) {
    const match = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    if (!match) throw Error(`Not an RGB color: ${css}`);
    return [...match.slice(1, 4).map(Number), Math.round(Number(match[4] ?? 1) * 255)]
        .map(byte => byte.toString(16).padStart(2, '0')).join('');
}

const rows = [];
try {
    for (const [name, applied, drawn = true] of [
        ['light-general', ['general']],
        ['dark-general', ['general', 'dark']],
        ['high-general-stock', ['general', 'stock']],
        ['focus-before-stock', ['general', 'focus', 'stock']],
        ['focus-after-stock', ['combined', 'focus', 'general']],
        ['transparent-focus', ['general', 'clear', 'dark']],
        ['draw-removed', ['general', 'clear', 'dark'], false],
        ['draw-restored', ['general']],
        ['all-paint-removed', []],
    ]) {
        view.dispatch({effects: [paint.reconfigure(applied.map(id => layers[id])), draw.reconfigure(drawn ? drawing : [])]});
        const fill = {};
        for (const focus of [true, false]) {
            if (focus) view.focus();
            else view.contentDOM.blur();
            view.update([]);
            view.measure();
            if (view.hasFocus !== focus || view.dom.classList.contains('cm-focused') !== focus ||
                !view.state.selection.eq(selection) || view.state.doc.toString() !== doc) {
                throw Error(`Unexpected editor state: ${name}, focus=${focus}`);
            }
            const marks = view.scrollDOM.querySelectorAll('.cm-selectionLayer .cm-selectionBackground');
            if (marks.length !== Number(drawn) || (drawn && marks[0].getBoundingClientRect().width <= 0)) {
                throw Error(`Unexpected drawn selection: ${name}, focus=${focus}`);
            }
            fill[focus ? 'focused' : 'blurred'] = drawn ? rgba(getComputedStyle(marks[0]).backgroundColor) : null;
        }
        rows.push(JSON.stringify({name, applied, drawn, dark: view.state.facet(EditorView.darkTheme), fill}));
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows;
