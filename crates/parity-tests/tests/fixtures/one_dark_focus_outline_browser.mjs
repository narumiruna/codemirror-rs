// Capture with capture_browser_fixture.mjs and @codemirror/search,@codemirror/theme-one-dark.
import {Compartment, EditorSelection, Prec} from '@codemirror/state';
import {syntaxHighlighting} from '@codemirror/language';
import {openSearchPanel, search} from '@codemirror/search';
import {oneDark, oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

function focusRule(outline) {
    return EditorView.theme({'&.cm-focused': {outline}});
}

const solid = focusRule('2px solid #9bc7ff');
const dotted = focusRule('3px dotted #ffd36b');
const extensions = {
    dark: EditorView.theme({}, {dark: true}),
    highlight: syntaxHighlighting(oneDarkHighlightStyle),
    theme: oneDarkTheme,
    combined: oneDark,
    solid,
    dotted,
    lowDotted: Prec.low(dotted),
    highSolid: Prec.high(solid),
    hide: Prec.highest(focusRule('none')),
};
const cases = [
    ['light-focused', 'editor', []],
    ['light-blurred', 'outside', []],
    ['dark-only', 'editor', ['dark']],
    ['highlight-only', 'editor', ['highlight']],
    ['one-dark', 'editor', ['theme']],
    ['find-focused', 'find', ['theme']],
    ['combined-refocused', 'editor', ['combined']],
    ['host-dotted', 'editor', ['theme', 'lowDotted']],
    ['first-solid', 'editor', ['theme', 'solid', 'dotted']],
    ['first-dotted', 'editor', ['theme', 'dotted', 'solid']],
    ['higher-solid', 'editor', ['theme', 'dotted', 'highSolid']],
    ['explicit-hidden', 'editor', ['theme', 'highSolid', 'hide']],
    ['override-present-find-focused', 'find', ['theme', 'highSolid']],
    ['override-removed', 'editor', ['theme']],
    ['theme-removed', 'editor', []],
];

function outline(style) {
    if (style.outlineStyle === 'none') return null;
    const channels = /^rgb\((\d+), (\d+), (\d+)\)$/.exec(style.outlineColor);
    if (!channels || !['dotted', 'solid'].includes(style.outlineStyle) || style.outlineOffset !== '0px') {
        throw new Error(`unexpected outline: ${style.outline} at ${style.outlineOffset}`);
    }
    const color = channels.slice(1).map(channel => Number(channel).toString(16).padStart(2, '0')).join('') + 'ff';
    return [style.outlineStyle, Number.parseFloat(style.outlineWidth), color];
}

const outside = document.body.appendChild(document.createElement('button'));
outside.textContent = 'Outside editor';
const slot = new Compartment();
const doc = 'needle\nnext';
const selection = EditorSelection.single(6, 0);
const view = new EditorView({doc, selection, extensions: [search(), slot.of([])], parent: document.body});
const rows = [];
try {
    if (!openSearchPanel(view)) throw new Error('Search did not open');
    const find = view.dom.querySelector('.cm-search input[name=search]');
    if (!find) throw new Error('missing Find field');
    for (const [name, focus, layers] of cases) {
        const target = {editor: view.contentDOM, find, outside}[focus];
        if (focus === 'editor') view.focus();
        else target.focus();
        view.dispatch({effects: slot.reconfigure(layers.map(layer => extensions[layer]))});
        const editorFocused = focus === 'editor';
        if (document.activeElement !== target || view.hasFocus !== editorFocused ||
            view.dom.classList.contains('cm-focused') !== editorFocused) throw new Error(`unexpected focus: ${name}`);
        if (view.state.doc.toString() !== doc || !view.state.selection.eq(selection)) {
            throw new Error(`document or selection changed: ${name}`);
        }
        if (getComputedStyle(view.contentDOM).outlineStyle !== 'none') throw new Error(`content outlined: ${name}`);
        rows.push({name, focus, layers, dark: view.state.facet(EditorView.darkTheme),
            outline: outline(getComputedStyle(view.dom))});
    }
} finally {
    view.destroy();
    outside.remove();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
