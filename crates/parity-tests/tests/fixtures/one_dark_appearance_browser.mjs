// node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archive-root> <chrome> @codemirror/theme-one-dark crates/parity-tests/tests/fixtures/one_dark_appearance_browser.mjs
// Captured with Chrome for Testing 158.0.8127.18 and SHA-512-verified npm packages.
import {HighlightStyle, highlightingFor, syntaxHighlighting} from '@codemirror/language';
import {Compartment} from '@codemirror/state';
import {oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, showPanel} from '@codemirror/view';
import {tags} from '@lezer/highlight';

const style = (specs, themeType) => HighlightStyle.define(specs, {themeType});
const fallback = syntaxHighlighting(style([
    {tag: tags.keyword, color: '#115533'},
    {tag: tags.punctuation, color: '#336655'},
]), {fallback: true});
const host = dark => EditorView.theme({'&': {color: '#a1b2c3', backgroundColor: '#142536'}}, {dark});
const layers = {
    empty: [],
    lightHost: host(false),
    darkHost: host(true),
    darkFlag: EditorView.darkTheme.of(true),
    stock: oneDarkTheme,
    syntax: syntaxHighlighting(oneDarkHighlightStyle),
    darkSyntax: syntaxHighlighting(style([{tag: tags.keyword, color: '#80a0ff'}], 'dark')),
    lightSyntax: syntaxHighlighting(style([{tag: tags.keyword, color: '#363e70'}], 'light')),
};
const slots = Object.fromEntries(['syntax', 'host', 'appearance', 'stock', 'dark', 'light']
    .map(name => [name, new Compartment()]));
const panel = showPanel.of(() => ({dom: document.createElement('div'), top: true}));
const doc = 'one dark';
const selection = {anchor: 1, head: 4};
const view = new EditorView({doc, selection, parent: document.body,
    extensions: [fallback, panel, Object.values(slots).map(slot => slot.of([]))]});
const rows = [];

function rgb(value) {
    if (value === 'rgba(0, 0, 0, 0)') return null;
    const match = /^rgb\((\d+), (\d+), (\d+)\)$/.exec(value);
    if (!match) throw new Error(`unexpected color: ${value}`);
    return match.slice(1).map(n => Number(n).toString(16).padStart(2, '0')).join('') + 'ff';
}

function syntaxColor(tag) {
    const cls = highlightingFor(view.state, [tag]);
    if (!cls) return null;
    const probe = document.createElement('span');
    probe.className = cls;
    view.contentDOM.querySelector('.cm-line').appendChild(probe);
    const color = rgb(getComputedStyle(probe).color);
    probe.remove();
    return color;
}

function step(name, ...changes) {
    view.dispatch({effects: changes.map(([slot, layer]) => slots[slot].reconfigure(layers[layer]))});
    const {anchor, head} = view.state.selection.main;
    if (view.state.doc.toString() !== doc || anchor !== selection.anchor || head !== selection.head)
        throw new Error(`edited document or selection: ${name}`);
    const root = getComputedStyle(view.dom);
    const panel = getComputedStyle(view.dom.querySelector('.cm-panels-top'));
    rows.push(JSON.stringify({name, changes, dark: view.state.facet(EditorView.darkTheme),
        stockPanel: panel.borderBottomWidth === '2px' ? rgb(panel.backgroundColor) : null,
        background: rgb(root.backgroundColor),
        keyword: syntaxColor(tags.keyword), punctuation: syntaxColor(tags.punctuation)}));
}

try {
    step('bare');
    step('dark-appearance-without-paint', ['appearance', 'darkFlag']);
    step('one-dark-syntax-only', ['appearance', 'empty'], ['syntax', 'syntax']);
    step('inactive-dark-syntax-uses-fallback', ['syntax', 'empty'], ['dark', 'darkSyntax']);
    step('light-host-keeps-fallback', ['host', 'lightHost']);
    step('dark-host-activates-dark-syntax', ['host', 'darkHost']);
    step('light-syntax-inactive', ['light', 'lightSyntax']);
    step('stock-and-host-dark', ['stock', 'stock']);
    step('remove-dark-host', ['host', 'empty']);
    step('restore-dark-host', ['host', 'darkHost']);
    step('remove-stock-view', ['stock', 'empty']);
    step('direct-dark-with-light-host', ['appearance', 'darkFlag'], ['host', 'lightHost']);
    step('remove-last-dark-source', ['appearance', 'empty']);
    step('one-dark-syntax-and-direct-dark', ['appearance', 'darkFlag'], ['syntax', 'syntax']);
    step('one-dark-syntax-and-light', ['appearance', 'empty']);
    step('light-syntax-without-one-dark', ['syntax', 'empty']);
    step('fallback-restored', ['light', 'empty']);
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows;
