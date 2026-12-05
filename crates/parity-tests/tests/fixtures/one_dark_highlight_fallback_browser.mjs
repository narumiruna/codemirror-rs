// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/lang-javascript.
import {javascript} from '@codemirror/lang-javascript';
import {HighlightStyle, syntaxHighlighting} from '@codemirror/language';
import {Compartment, Prec} from '@codemirror/state';
import {oneDark, oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';
import {tags} from '@lezer/highlight';

const customStyle = HighlightStyle.define([{tag: tags.keyword, color: '#2468ac', fontStyle: 'italic'}]);
const freshStyle = HighlightStyle.define(oneDarkHighlightStyle.specs);
const freshCustomStyle = HighlightStyle.define(customStyle.specs);
const layers = {
    theme: oneDarkTheme,
    combined: oneDark,
    highlight: syntaxHighlighting(oneDarkHighlightStyle),
    fallback: syntaxHighlighting(oneDarkHighlightStyle, {fallback: true}),
    freshActive: syntaxHighlighting(freshStyle),
    freshFallback: syntaxHighlighting(freshStyle, {fallback: true}),
    otherFallback: syntaxHighlighting(customStyle, {fallback: true}),
    freshCustomFallback: syntaxHighlighting(freshCustomStyle, {fallback: true}),
    custom: syntaxHighlighting(customStyle),
};
const doc = 'if (x) {}\n// note';
const anchor = doc.length;
const slot = new Compartment();
const view = new EditorView({doc, selection: {anchor}, parent: document.body,
    extensions: [javascript(), slot.of([])]});
const rows = [{doc, anchor}];
function color(css) {
    const match = /^rgb\((\d+), (\d+), (\d+)\)$/.exec(css);
    if (!match) throw new Error(`Unexpected syntax color: ${css}`);
    return match.slice(1).map(part => Number(part).toString(16).padStart(2, '0')).join('') + 'ff';
}
function measure(token) {
    const offset = doc.indexOf(token);
    const walker = document.createTreeWalker(view.contentDOM, NodeFilter.SHOW_TEXT);
    for (let node; (node = walker.nextNode());) {
        const from = view.posAtDOM(node);
        if (from > offset || from + node.length < offset + token.length) continue;
        const parent = node.parentElement;
        if (parent.classList.contains('cm-line')) return {color: null, italic: false};
        const css = getComputedStyle(parent);
        return {color: color(css.color), italic: css.fontStyle === 'italic'};
    }
    throw new Error(`Missing rendered token: ${token}`);
}
try {
    for (const [name, applied] of [
        ['bare', []],
        ['view-only', ['theme']],
        ['stock-fallback', ['fallback']],
        ['first-fallback-only', ['otherFallback', 'fallback']],
        ['fallback-does-not-activate-style', ['fallback', 'custom']],
        ['custom-over-stock', ['custom', 'highlight']],
        ['fallback-first', ['fallback', 'custom', 'highlight']],
        ['fallback-after-custom', ['custom', 'fallback', 'highlight']],
        ['combined-fallback-first', ['fallback', 'custom', 'combined']],
        ['combined-fallback-high', ['custom', 'combined', 'fallback:high']],
        ['combined-without-fallback', ['custom', 'combined']],
        ['fresh-active', ['fallback', 'custom', 'freshActive']],
        ['fresh-fallback', ['freshFallback', 'custom', 'highlight']],
        ['stock-before-custom', ['combined', 'custom']],
        ['fresh-custom-fallback', ['freshCustomFallback', 'combined', 'custom']],
        ['shared-custom-combined', ['otherFallback', 'combined', 'custom']],
        ['shared-custom-split', ['otherFallback', 'theme', 'highlight', 'custom']],
        ['shared-custom-syntax-only', ['otherFallback', 'highlight', 'custom']],
        ['shared-custom-fallback-inactive', ['otherFallback', 'combined']],
        ['shared-custom-fallback-later', ['combined', 'otherFallback', 'custom']],
        ['removed', []],
    ]) {
        view.dispatch({effects: slot.reconfigure(applied.map(label => {
            const [layer, precedence] = label.split(':');
            return precedence === 'high' ? Prec.high(layers[layer]) : layers[layer];
        }))});
        if (view.state.doc.toString() !== doc || !view.state.selection.main.empty ||
            view.state.selection.main.anchor !== anchor) throw new Error(`Editor changed: ${name}`);
        rows.push({name, applied, dark: view.state.facet(EditorView.darkTheme),
            keyword: measure('if'), comment: measure('// note')});
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
