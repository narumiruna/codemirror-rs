// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/search.
import {openSearchPanel, search, SearchQuery, setSearchQuery} from '@codemirror/search';
import {Compartment} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const doc = 'one one';
const features = search();
const host = EditorView.theme({
    '.cm-searchMatch.cm-searchMatch-selected': {backgroundColor: '#2468ac'},
});
const selected = '.cm-searchMatch.cm-searchMatch-selected';
const ordinary = '.cm-searchMatch:not(.cm-searchMatch-selected)';
const open = (parent, styles) => {
    const view = new EditorView({parent, doc, selection: {anchor: 0, head: 3},
        extensions: [features, styles]});
    openSearchPanel(view);
    view.dispatch({effects: setSearchQuery.of(new SearchQuery({search: 'one'}))});
    view.measure();
    return view;
};
function rgba(css) {
    const [, r, g, b, a = 1] = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    return ((+r << 24) | (+g << 16) | (+b << 8) | Math.round(a * 255)) >>> 0;
}
function paint(view) {
    if (view.state.doc.toString() !== doc || view.state.selection.main.from !== 0 ||
        view.state.selection.main.to !== 3 || !view.state.facet(EditorView.darkTheme)) {
        throw Error('Unexpected editor state');
    }
    return [selected, ordinary].map(selector => {
        const mark = view.dom.querySelector(selector);
        if (mark?.textContent !== 'one') throw Error(`Missing Find mark: ${selector}`);
        const css = view.dom.ownerDocument.defaultView.getComputedStyle(mark);
        return [rgba(css.backgroundColor), rgba(css.outlineColor), css.outlineWidth];
    });
}
const slot = new Compartment();
const a = open(document.body, slot.of([host, oneDarkTheme]));
const original = a.state, classes = a.dom.className;
const rows = [{step: 'open', a: paint(a)}];
const b = open(document.body, [oneDarkTheme, host]);
rows.push({step: 'peer joins', a: paint(a), b: paint(b)});
b.destroy();
rows.push({step: 'peer closes', a: paint(a)});
const shadow = document.body.appendChild(document.createElement('div')).attachShadow({mode: 'open'});
const c = open(shadow, [host, oneDarkTheme]);
rows.push({step: 'isolated root', a: paint(a), c: paint(c)});
a.measure();
if (a.state !== original || a.dom.className !== classes) throw Error('Editor A was reconfigured');
const d = open(document.body, [oneDarkTheme]);
a.dispatch({effects: slot.reconfigure([oneDarkTheme, host])});
a.dispatch({effects: slot.reconfigure([host, oneDarkTheme])});
rows.push({step: 'A remounts, host still scoped', a: paint(a), d: paint(d)});
for (const view of [d, c, a]) view.destroy();
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
