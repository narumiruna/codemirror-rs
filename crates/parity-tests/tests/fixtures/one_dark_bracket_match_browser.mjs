import {bracketMatching} from '@codemirror/language';
import {Compartment, EditorSelection, EditorState, Prec} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const general = Prec.high(EditorView.theme({
    '.cm-matchingBracket': {backgroundColor: '#705060c0', outline: '2px solid #abcdef'},
    '.cm-nonmatchingBracket': {backgroundColor: '#804060ff', outline: '2px solid #fedcba'},
}));
const focused = Prec.low(EditorView.theme({
    '&.cm-focused .cm-matchingBracket': {backgroundColor: '#3090c0b0'},
    '&.cm-focused .cm-nonmatchingBracket': {outline: 'none'},
}));
const reset = Prec.high(EditorView.theme({
    '&.cm-focused .cm-matchingBracket': {backgroundColor: 'transparent', outline: 'none'},
}));
const extensions = {
    brackets: bracketMatching(),
    dark: EditorView.theme({}, {dark: true}),
    theme: oneDarkTheme,
    general, focused, reset,
};
const cases = [
    ['light-focused', true, ['brackets']],
    ['light-blurred', false, ['brackets']],
    ['dark-focused', true, ['brackets', 'dark']],
    ['general-focused', true, ['brackets', 'general']],
    ['general-blurred', false, ['brackets', 'general']],
    ['focus-override', true, ['brackets', 'general', 'focused']],
    ['one-dark-focused', true, ['brackets', 'theme', 'general', 'focused']],
    ['one-dark-blurred', false, ['brackets', 'theme']],
    ['focus-reset', true, ['brackets', 'theme', 'general', 'reset']],
    ['remove-matcher', true, ['theme']],
    ['restore-stock', true, ['brackets']],
];
const doc = '🦀 (x)\n(y]';
const selection = EditorSelection.create(['🦀 ('.length, doc.indexOf('(y]') + 1]
    .map(pos => EditorSelection.cursor(pos))).toJSON();
const slot = new Compartment();
const view = new EditorView({doc, selection: EditorSelection.fromJSON(selection), parent: document.body,
    extensions: [EditorState.allowMultipleSelections.of(true), slot.of([])]});

function rgba(css) {
    const [, r, g, b, alpha = 1] = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    return [r, g, b, Math.round(alpha * 255)].map(n => Number(n).toString(16).padStart(2, '0')).join('');
}

function check(condition, details) {
    if (!condition) throw new Error(details);
}

const rows = [{doc, selection}];
try {
    for (const [name, focus, layers] of cases) {
        if (focus) view.focus();
        else view.contentDOM.blur();
        view.dispatch({effects: slot.reconfigure(layers.map(layer => extensions[layer]))});
        check(view.hasFocus === focus && view.dom.classList.contains('cm-focused') === focus, `${name}: focus`);
        check(view.state.doc.toString() === doc, `${name}: document`);
        check(JSON.stringify(view.state.selection.toJSON()) === JSON.stringify(selection), `${name}: selection`);
        const marks = Array.from(view.contentDOM.querySelectorAll('.cm-matchingBracket, .cm-nonmatchingBracket'), node => {
            const css = getComputedStyle(node);
            check(css.outlineStyle === 'none' || css.outlineStyle === 'solid', `${name}: ${css.outlineStyle}`);
            return {at: view.posAtDOM(node), text: node.textContent, matched: node.classList.contains('cm-matchingBracket'),
                background: rgba(css.backgroundColor), outline: css.outlineStyle === 'none'
                    ? null : [parseFloat(css.outlineWidth), rgba(css.outlineColor)]};
        });
        check(marks.length === (layers.includes('brackets') ? 4 : 0), `${name}: mark count ${marks.length}`);
        rows.push({name, focus, layers, dark: view.state.facet(EditorView.darkTheme), marks});
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
