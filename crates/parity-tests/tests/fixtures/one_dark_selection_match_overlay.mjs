// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/search.
import {Compartment, Prec} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';
import {SearchQuery, closeSearchPanel, highlightSelectionMatches, openSearchPanel,
    search, setSearchQuery} from '@codemirror/search';

const doc = '🦀 foobar foo foo';
const selection = {anchor: doc.length, head: doc.length - 3};
const slot = new Compartment();
const host = EditorView.theme({'.cm-selectionMatch': {
    backgroundColor: '#c8643280', outline: '2px solid #010203',
}});
const view = new EditorView({doc, selection, parent: document.body,
    extensions: [search(), highlightSelectionMatches(), slot.of(oneDarkTheme)]});
const rows = [{doc, selection: view.state.selection.toJSON()}];

function rgba(css) {
    const [, r, g, b, alpha = 1] = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    return [r, g, b, Math.round(alpha * 255)]
        .map(part => Number(part).toString(16).padStart(2, '0')).join('');
}

function sample() {
    const chars = [];
    const walker = document.createTreeWalker(view.contentDOM, NodeFilter.SHOW_TEXT);
    for (let node; (node = walker.nextNode());) {
        const mark = node.parentElement.closest('.cm-selectionMatch');
        const find = node.parentElement.closest('.cm-searchMatch');
        if (!mark && !find) continue;
        const css = mark && getComputedStyle(mark);
        if (css && !['none', 'solid'].includes(css.outlineStyle)) {
            throw new Error(`Unexpected outline: ${css.outlineStyle}`);
        }
        for (let i = 0; i < node.length; i++) {
            chars.push({at: view.posAtDOM(node, i), text: node.data[i],
                find: find ? find.classList.contains('cm-searchMatch-selected') ? 'current' : 'match' : null,
                insideFind: Boolean(mark?.closest('.cm-searchMatch')),
                selection: css ? {background: rgba(css.backgroundColor), outline: css.outlineStyle === 'none'
                    ? null : [parseFloat(css.outlineWidth), rgba(css.outlineColor)]} : null});
        }
    }
    return chars;
}

try {
    for (const [name, paint, query] of [
        ['partial', oneDarkTheme, 'oob'],
        ['exact', oneDarkTheme, 'foo'],
        ['high-override', [Prec.high(host), oneDarkTheme], 'oob'],
        ['low-override', [Prec.low(host), oneDarkTheme], 'oob'],
        ['bare', [], 'oob'],
        ['dark-only', EditorView.theme({}, {dark: true}), 'oob'],
        ['closed', oneDarkTheme, null],
        ['removed', [], null],
    ]) {
        if (query === null) closeSearchPanel(view);
        else openSearchPanel(view);
        view.dispatch({effects: [slot.reconfigure(paint),
            ...(query === null ? [] : [setSearchQuery.of(new SearchQuery({search: query}))])]});
        view.measure();
        const {anchor, head} = view.state.selection.main;
        if (view.state.doc.toString() !== doc || anchor !== selection.anchor || head !== selection.head) {
            throw new Error(`Document or selection changed: ${name}`);
        }
        const chars = sample();
        const marked = chars.filter(char => char.selection);
        const nested = marked.filter(char => char.insideFind);
        if (marked.length !== 6 || nested.length !== (query === 'oob' ? 2 : query === 'foo' ? 6 : 0)) {
            throw new Error(`Unexpected selection-match nesting: ${name}: ${JSON.stringify(chars)}`);
        }
        rows.push({name, query, dark: view.state.facet(EditorView.darkTheme), chars});
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
