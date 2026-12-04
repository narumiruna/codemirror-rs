// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/lang-javascript.
import {javascript, javascriptLanguage} from '@codemirror/lang-javascript';
import {HighlightStyle, syntaxHighlighting} from '@codemirror/language';
import {Compartment} from '@codemirror/state';
import {oneDark, oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';
import {tags} from '@lezer/highlight';

const spec = [{tag: tags.keyword, color: '#2468ac', fontStyle: 'italic'}];
const customStyle = HighlightStyle.define(spec);
const custom = syntaxHighlighting(customStyle);
const doc = 'const value = 1;';
function mount(parent, extensions) {
    const slot = new Compartment();
    const view = new EditorView({parent, doc, extensions: [javascript(), slot.of(extensions)]});
    return {view, set: ext => view.dispatch({effects: slot.reconfigure(ext)})};
}
function styleFor(token) {
    return token.ownerDocument.defaultView.getComputedStyle(token);
}
function witnessPaint({view}) {
    const token = [...view.contentDOM.querySelectorAll('span')].find(e => e.textContent === 'const');
    const style = styleFor(token);
    return {color: style.color, italic: style.fontStyle, classes: token.className.split(' ')};
}

// Keep the five authoritative Chromium witness rows verbatim.
const a = mount(document.body, [custom, oneDark]);
const before = witnessPaint(a);
const b = mount(document.body, [oneDark, custom]);
const rows = [
    {step: 'a alone', a: before},
    {step: 'b joins same Document', a: witnessPaint(a), b: witnessPaint(b)},
];
b.view.destroy();
rows.push({step: 'b destroyed without a update', a: witnessPaint(a)});
a.set([]);
a.set([custom, oneDark]);
rows.push({step: 'a remounts', a: witnessPaint(a)});
const shadow = document.body.appendChild(document.createElement('div')).attachShadow({mode: 'open'});
const c = mount(shadow, [oneDark, custom]);
rows.push({step: 'c joins in a ShadowRoot', a: witnessPaint(a), c: witnessPaint(c)});
c.view.destroy();
a.view.destroy();

const fallback = style => syntaxHighlighting(style, {fallback: true});
const scopedSpec = [{tag: tags.keyword, color: '#417352'}];
const nonRoot = javascriptLanguage.parser.nodeSet.types.find(type => type.name === 'VariableDeclaration');
const darkOnly = HighlightStyle.define(
    [{tag: tags.keyword, color: '#13579b', fontStyle: 'normal', fontWeight: 'bold'}],
    {themeType: 'dark'},
);
const freshCustom = HighlightStyle.define(spec);
const scoped = HighlightStyle.define(scopedSpec, {scope: javascriptLanguage});
const missed = HighlightStyle.define(scopedSpec, {scope: nonRoot});
const bold = HighlightStyle.define([{tag: tags.keyword, fontWeight: 'bold'}]);
const extensions = {
    combined: () => oneDark,
    theme: () => oneDarkTheme,
    stock: () => syntaxHighlighting(oneDarkHighlightStyle),
    custom: () => syntaxHighlighting(customStyle),
    customFallback: () => fallback(customStyle),
    freshCustom: () => syntaxHighlighting(freshCustom),
    dark: () => EditorView.darkTheme.of(true),
    darkOnly: () => syntaxHighlighting(darkOnly),
    darkFallback: () => fallback(darkOnly),
    scoped: () => syntaxHighlighting(scoped),
    missed: () => syntaxHighlighting(missed),
    missedFallback: () => fallback(missed),
    bold: () => syntaxHighlighting(bold),
};

function controlPaint({view}) {
    const walker = view.dom.ownerDocument.createTreeWalker(view.contentDOM, NodeFilter.SHOW_TEXT);
    for (let node; (node = walker.nextNode());) {
        if (view.posAtDOM(node) !== 0 || !node.textContent.startsWith('const')) continue;
        const parent = node.parentElement;
        if (parent.classList.contains('cm-line')) return {color: null, italic: false, bold: false};
        const style = styleFor(parent);
        return {color: style.color, italic: style.fontStyle === 'italic', bold: style.fontWeight === '700'};
    }
    throw new Error('Missing rendered keyword');
}

function controls(transitions) {
    const frame = document.body.appendChild(document.createElement('iframe'));
    const active = new Map();
    try {
        for (const [step, operation, editor, layers] of transitions) {
            const applied = layers?.map(name => extensions[name]());
            switch (operation) {
                case 'open': active.set(editor, mount(frame.contentDocument.body, applied)); break;
                case 'set': active.get(editor).set(applied); break;
                case 'edit': active.get(editor).view.dispatch({changes: {from: doc.length, insert: ' '}}); break;
                default: throw new Error(operation);
            }
            const paint = Object.fromEntries([...active].map(([key, fixture]) => [key, controlPaint(fixture)]));
            rows.push({step, operation, editor, layers, paint});
        }
    } finally {
        for (const {view} of active.values()) view.destroy();
        frame.remove();
    }
}

controls([
    ['control baseline', 'open', 'a', ['custom', 'combined']],
    ['control peer reverses order', 'open', 'b', ['combined', 'custom']],
    ['text edit does not remount', 'edit', 'a'],
    ['equal module list does not remount', 'set', 'a', ['custom', 'combined']],
    ['earlier fallback also registers the active module', 'set', 'a', ['customFallback', 'combined', 'custom']],
    ['peer takes back order', 'set', 'b', ['custom', 'combined']],
    ['peer reverses order again', 'set', 'b', ['combined', 'custom']],
    ['duplicate count change remounts', 'set', 'a', ['custom', 'combined']],
    ['equal separate definition does not move the original', 'set', 'b', ['combined', 'freshCustom']],
    ['fallback module moves shared paint but does not emit classes', 'set', 'b', ['combined', 'customFallback']],
    ['only first fallback even when it misses scope', 'set', 'b', ['missedFallback', 'customFallback']],
    ['fallback ignores appearance', 'set', 'b', ['darkFallback', 'customFallback']],
    ['dark active wins and resets italic', 'set', 'a', ['darkOnly', 'custom', 'combined']],
    ['light peer mounts inactive dark module', 'set', 'b', ['stock', 'custom', 'darkOnly']],
    ['dark editor changes order before appearance update', 'set', 'a', ['custom', 'darkOnly', 'combined']],
    ['appearance changes selection without remounting', 'set', 'b', ['stock', 'custom', 'darkOnly', 'dark']],
    ['scope mismatch still suppresses fallback', 'set', 'b', ['missed', 'darkFallback']],
    ['matching language scope paints', 'set', 'b', ['scoped', 'darkFallback']],
]);
controls([
    ['retained middle module baseline', 'open', 'c', ['bold', 'custom', 'stock']],
    ['repeated registrations move around a retained module', 'open', 'd', ['bold', 'stock', 'bold', 'stock']],
]);

controls([
    ['view theme baseline', 'open', 'e', ['custom', 'stock']],
    ['view theme peer reverses order', 'open', 'f', ['stock', 'custom']],
    ['install view theme without changing highlight definitions', 'set', 'e', ['custom', 'stock', 'theme']],
    ['peer installs view theme without changing highlight definitions', 'set', 'f', ['stock', 'custom', 'theme']],
    ['remove view theme without changing highlight definitions', 'set', 'e', ['custom', 'stock']],
]);

globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
