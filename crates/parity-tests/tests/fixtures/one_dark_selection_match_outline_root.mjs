// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/search.
import {Compartment} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';
import {SearchQuery, highlightSelectionMatches, openSearchPanel, search, setSearchQuery} from '@codemirror/search';

const doc = '🦀 foobar foo foo';
const selection = {anchor: doc.length, head: doc.length - 3};
const query = 'oob';
const solid = EditorView.theme({'.cm-selectionMatch': {outline: '2px solid #2468ac80'}});
const hidden = EditorView.theme({'.cm-selectionMatch': {outline: 'none'}});
const solidFirst = [solid, hidden, oneDarkTheme];
const hiddenFirst = [hidden, solid, oneDarkTheme];
const rows = [{doc, selection, query}];

function open(parent, styles) {
    const view = new EditorView({doc, selection, parent,
        extensions: [search(), highlightSelectionMatches(), styles]});
    openSearchPanel(view);
    view.dispatch({effects: setSearchQuery.of(new SearchQuery({search: query}))});
    return view;
}
function rgba(css) {
    const [, r, g, b, alpha = 1] = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    return ((+r << 24) | (+g << 16) | (+b << 8) | Math.round(alpha * 255)) >>> 0;
}
function paint(view) {
    const {anchor, head} = view.state.selection.main;
    if (view.state.doc.toString() !== doc || anchor !== selection.anchor || head !== selection.head)
        throw Error('Document or selection changed');
    const fragments = [...view.contentDOM.querySelectorAll('.cm-selectionMatch')];
    if (fragments.map(mark => mark.textContent).join('/') !== 'f/oo/foo')
        throw Error('Unexpected selection-match fragments');
    return fragments.map(mark => {
        const css = mark.ownerDocument.defaultView.getComputedStyle(mark);
        if (!['none', 'solid'].includes(css.outlineStyle)) throw Error(css.outlineStyle);
        return [view.posAtDOM(mark, 0), mark.textContent, Boolean(mark.closest('.cm-searchMatch')),
            rgba(css.backgroundColor), css.outlineStyle === 'none' ? null :
                [parseFloat(css.outlineWidth), rgba(css.outlineColor)]];
    });
}
// Use separate documents, since style-mod can share a stylesheet among shadow roots.
const isolatedBody = () => document.body.appendChild(document.createElement('iframe')).contentDocument.body;
for (const [order, parent, first, second] of [
    ['solid first', document.body, solidFirst, hiddenFirst],
    ['hidden first', isolatedBody(), hiddenFirst, solidFirst],
]) {
    const slot = new Compartment();
    const a = open(parent, slot.of(first));
    const original = a.state;
    const record = (step, extra = {}) => rows.push({order, step, a: paint(a), ...extra});
    record('opens');
    const b = open(parent, second);
    record('peer joins', {b: paint(b)});
    b.destroy();
    record('peer closes');
    if (a.state !== original) throw Error('Peer changed A state');
    const c = open(isolatedBody(), first);
    record('independent root', {c: paint(c)});
    c.destroy();
    const d = open(parent, [oneDarkTheme, solid]);
    record('solid still scoped', {d: paint(d)});
    for (const styles of [second, first]) a.dispatch({effects: slot.reconfigure(styles)});
    record('A remounts', {d: paint(d)});
    a.dispatch({effects: slot.reconfigure([oneDarkTheme, hidden])});
    record('A retains reset', {d: paint(d)});
    a.dispatch({effects: slot.reconfigure(oneDarkTheme)});
    record('A drops overrides');
    d.destroy();
    a.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
