// Capture with capture_browser_fixture.mjs and @codemirror/search,@codemirror/theme-one-dark.
import {syntaxHighlighting} from '@codemirror/language';
import {
    SearchQuery, closeSearchPanel, getSearchQuery, openSearchPanel, search,
    searchPanelOpen, setSearchQuery,
} from '@codemirror/search';
import {Compartment, EditorSelection, EditorState, Prec} from '@codemirror/state';
import {oneDark, oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const dark = EditorView.theme({}, {dark: true});
const general = EditorView.theme({'.cm-searchMatch': {
    backgroundColor: '#24486c80', outline: '2px solid #8e401c',
}});
const selected = EditorView.theme({'.cm-searchMatch.cm-searchMatch-selected': {
    backgroundColor: 'transparent', outline: 'none',
}});
const outlineOnly = EditorView.theme({'.cm-searchMatch': {outline: '3px solid #156449'}});
const slot = new Compartment();
const doc = '🦀 needle | needle | needle';
const selection = EditorSelection.create([EditorSelection.range(9, 3), EditorSelection.range(21, 27)], 1);
const query = 'needle';
const view = new EditorView({
    doc, selection, parent: document.body,
    extensions: [EditorState.allowMultipleSelections.of(true), search(), slot.of([])],
});

function rgba(css) {
    const [, r, g, b, alpha = 1] = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    return [r, g, b, Math.round(alpha * 255)]
        .map(byte => Number(byte).toString(16).padStart(2, '0')).join('');
}

function measure(mark) {
    const style = getComputedStyle(mark);
    if (!['none', 'solid'].includes(style.outlineStyle)) {
        throw new Error(`unexpected Find outline: ${style.outlineStyle}`);
    }
    return {
        from: view.posAtDOM(mark, 0), to: view.posAtDOM(mark, mark.childNodes.length),
        selected: mark.classList.contains('cm-searchMatch-selected'),
        background: rgba(style.backgroundColor),
        outline: style.outlineStyle === 'none' ? null : [parseFloat(style.outlineWidth), rgba(style.outlineColor)],
    };
}

const rows = [{doc, query, selection: selection.toJSON()}];
try {
    if (!openSearchPanel(view)) throw new Error('Search did not open');
    view.dispatch({effects: setSearchQuery.of(new SearchQuery({search: query}))});
    for (const [step, applied, open = true] of [
        ['light', []],
        ['highlight-only', syntaxHighlighting(oneDarkHighlightStyle)],
        ['dark', dark],
        ['theme', oneDarkTheme],
        ['combined', oneDark],
        ['theme-general-high', [oneDarkTheme, Prec.high(general)]],
        ['theme-general-low', [oneDarkTheme, Prec.low(general)]],
        ['selected-reset-low', [Prec.high(general), oneDarkTheme, Prec.low(selected)]],
        ['selected-reset-high', [Prec.high(general), oneDarkTheme, Prec.high(selected)]],
        ['dark-with-general', [dark, general]],
        ['light-outline-only', outlineOnly],
        ['removed', []],
        ['closed', oneDarkTheme, false],
        ['reopened', oneDarkTheme],
    ]) {
        if (open !== searchPanelOpen(view.state)) {
            if (!(open ? openSearchPanel(view) : closeSearchPanel(view))) {
                throw new Error(`Search panel did not change: ${step}`);
            }
        }
        view.dispatch({effects: slot.reconfigure(applied)});
        if (view.state.doc.toString() !== doc || !view.state.selection.eq(selection) ||
            getSearchQuery(view.state).search !== query) {
            throw new Error(`document, selection, or query changed: ${step}`);
        }
        const marks = Array.from(view.contentDOM.querySelectorAll('.cm-searchMatch'), measure);
        if (marks.length !== (open ? 3 : 0) || (open && marks.filter(mark => mark.selected).length !== 2)) {
            throw new Error(`unexpected Find marks: ${step}: ${JSON.stringify(marks)}`);
        }
        rows.push({step, open, dark: view.state.facet(EditorView.darkTheme), marks});
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
