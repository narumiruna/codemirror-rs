import {autocompletion, startCompletion} from '@codemirror/autocomplete';
import {highlightSelectionMatches, openSearchPanel, SearchQuery, search, setSearchQuery} from '@codemirror/search';
import {Prec} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, showTooltip} from '@codemirror/view';

const doc = 'one one\nx one y\nabc\ndef';
const theme = Prec.lowest(oneDarkTheme);
const tip = above => showTooltip.of({pos: above ? doc.length : 3, arrow: true, strictSide: true, above, create(view) {
    const dom = view.dom.ownerDocument.createElement('div');
    dom.textContent = above ? 'Above' : 'Below';
    return {dom};
}});
const features = [search(), highlightSelectionMatches(), tip(true), tip(false), autocompletion({
    closeOnBlur: false,
    override: [() => ({from: 0, filter: false, options: [{label: 'one'}, {label: 'two'}]})],
})];
const selected = '.cm-tooltip-autocomplete > ul > li[aria-selected="true"]';
const disabled = '.cm-tooltip-autocomplete-disabled';

async function ready(view) {
    for (let i = 0; i < 80; i++) {
        if (view.dom.querySelector(selected) && !view.dom.querySelector(disabled)) return;
        await new Promise(resolve => setTimeout(resolve, 10));
    }
    throw Error('No active selected completion');
}

async function open(root, themeFirst) {
    const view = new EditorView({root, parent: root.body, doc, selection: {anchor: 0, head: 3},
        extensions: themeFirst ? [theme, features] : [features, theme]});
    openSearchPanel(view);
    // Find matches the first two words. Selection matching also marks the third.
    view.dispatch({effects: setSearchQuery.of(new SearchQuery({search: '^one|one$', regexp: true}))});
    view.measure();
    if (!startCompletion(view)) throw Error('Completion did not start');
    await ready(view);
    return view;
}

function paint(view) {
    const style = (selector, pseudo) => {
        const element = view.dom.querySelector(selector);
        if (!element) throw Error(`Missing ${selector}`);
        return view.root.defaultView.getComputedStyle(element, pseudo);
    };
    const surface = selector => {
        const s = style(selector);
        return [s.backgroundColor, s.color];
    };
    const mark = selector => {
        const s = style(selector);
        return [s.backgroundColor, s.outlineColor, s.outlineWidth];
    };
    const arrow = (side, edge) => ['::before', '::after'].map(pseudo =>
        style(`.cm-tooltip-${side}:not(.cm-tooltip-autocomplete) .cm-tooltip-arrow`, pseudo)[edge]);
    if (!view.state.facet(EditorView.darkTheme) || view.state.doc.toString() !== doc ||
        view.state.selection.main.from !== 0 || view.state.selection.main.to !== 3) throw Error('Editor changed');
    const result = {
        find: mark('.cm-searchMatch:not(.cm-searchMatch-selected)'),
        current: mark('.cm-searchMatch-selected'),
        selection: style('.cm-selectionMatch:not(.cm-searchMatch *)').backgroundColor,
        nested: style('.cm-searchMatch .cm-selectionMatch').backgroundColor,
        tooltip: surface('.cm-tooltip:not(.cm-tooltip-autocomplete)'),
        tooltipBorder: style('.cm-tooltip:not(.cm-tooltip-autocomplete)').borderTopWidth,
        above: arrow('above', 'borderTopColor'),
        below: arrow('below', 'borderBottomColor'),
        menu: surface('.cm-tooltip-autocomplete'),
        selected: surface(selected),
    };
    // Restart a live query to keep the old list in its real pending state.
    if (!startCompletion(view)) throw Error('Completion did not restart');
    result.disabled = surface(`${disabled} > ul > li[aria-selected="true"]`);
    return result;
}

const rows = [];
for (const themeFirst of [true, false]) {
    const iframe = document.createElement('iframe');
    iframe.width = 600;
    iframe.height = 400;
    document.body.appendChild(iframe);
    const root = iframe.contentDocument;
    const a = await open(root, themeFirst);
    rows.push({themeFirst, step: 'open', a: paint(a)});
    await ready(a);
    const stateAtJoin = a.state, classes = a.dom.className;
    const b = await open(root, !themeFirst);
    if (a.state !== stateAtJoin || a.dom.className !== classes) throw Error('A changed at join');
    rows.push({themeFirst, step: 'join', a: paint(a), b: paint(b)});
    await ready(a);
    const stateAtClose = a.state;
    b.destroy();
    if (a.state !== stateAtClose || a.dom.className !== classes) throw Error('A changed at close');
    rows.push({themeFirst, step: 'close', a: paint(a)});
    a.destroy();
    iframe.remove();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
