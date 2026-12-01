// Capture with capture_browser_fixture.mjs and @codemirror/search,@codemirror/theme-one-dark.
import {Compartment, EditorSelection, Prec} from '@codemirror/state';
import {syntaxHighlighting} from '@codemirror/language';
import {SearchQuery, gotoLine, openSearchPanel, search, setSearchQuery} from '@codemirror/search';
import {oneDark, oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const dark = EditorView.theme({}, {dark: true});
const panel = Prec.high(EditorView.theme({
    '.cm-panels': {color: '#8e401c', backgroundColor: '#dbeaff'},
}));
const inner = EditorView.theme({
    '.cm-search': {color: '#ab6824', backgroundColor: '#24486c80'},
    '.cm-goto-line label': {color: '#156449', backgroundColor: '#854142'},
});
const slot = new Compartment();
const doc = 'needle\nnext';
const selection = EditorSelection.single(0, 6);
const view = new EditorView({
    doc, selection,
    extensions: [search({top: true}), slot.of([])],
    parent: document.body,
});

function rgba(css) {
    const channels = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    if (!channels) throw new Error(`unexpected color: ${css}`);
    const bytes = [...channels.slice(1, 4).map(Number), Math.round(255 * Number(channels[4] ?? 1))];
    return bytes.map(byte => byte.toString(16).padStart(2, '0')).join('');
}

function surface(style) {
    return {foreground: rgba(style.color), background: rgba(style.backgroundColor)};
}

function measure(input) {
    const style = getComputedStyle(input);
    const stroke = ['Top', 'Right', 'Bottom', 'Left'].map(edge => [
        style[`border${edge}Style`], style[`border${edge}Width`], rgba(style[`border${edge}Color`]),
    ]);
    const group = input.closest('.cm-panels');
    return {
        placement: group.matches('.cm-panels-top') ? 'top' : 'bottom',
        parent: surface(getComputedStyle(input.parentElement)),
        paint: surface(style),
        stroke,
    };
}

const rows = [];
try {
    if (!openSearchPanel(view)) throw new Error('Search did not open');
    view.dispatch({effects: setSearchQuery.of(new SearchQuery({search: 'needle', replace: ' 🦀 '}))});
    if (!gotoLine(view)) throw new Error('Go to line did not open');
    const inputs = ['search', 'replace', 'line'].map(name => {
        const input = view.dom.querySelector(`input[name=${name}].cm-textfield`);
        if (!input) throw new Error(`missing text field: ${name}`);
        return input;
    });
    const values = inputs.map(input => input.value);
    if (document.activeElement !== inputs[2]) throw new Error('Go to line field did not receive focus');
    const highlight = syntaxHighlighting(oneDarkHighlightStyle);
    for (const [step, applied] of [
        ['light', []],
        ['highlight only', highlight],
        ['dark', dark],
        ['theme', oneDarkTheme],
        ['combined', oneDark],
        ['panel override', [oneDark, panel]],
        ['themed parents', [oneDark, panel, inner]],
        ['dark parents', [dark, panel, inner]],
        ['light parents', [panel, inner]],
        ['removed', []],
    ]) {
        view.dispatch({effects: slot.reconfigure(applied)});
        if (view.state.doc.toString() !== doc || !view.state.selection.eq(selection)) {
            throw new Error(`document or selection changed: ${step}`);
        }
        if (inputs.some((input, index) => !view.dom.contains(input) || input.value !== values[index])) {
            throw new Error(`field replaced or value changed: ${step}`);
        }
        if (document.activeElement !== inputs[2]) throw new Error(`focus changed: ${step}`);
        rows.push({step, fields: inputs.map(measure)});
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
