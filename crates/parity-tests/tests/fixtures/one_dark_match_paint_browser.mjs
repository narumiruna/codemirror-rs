// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark (6.1.3).
// Use stock mark classes in an actual EditorView, but supply the marks so the
// probe measures CSS paint, not when the Find or bracket providers emit marks.
import {highlightingFor, syntaxHighlighting} from '@codemirror/language';
import {Compartment, Prec} from '@codemirror/state';
import {oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {Decoration, EditorView} from '@codemirror/view';
import {tags} from '@lezer/highlight';

const selectors = {
    search: '.cm-searchMatch',
    selectedSearch: '.cm-searchMatch.cm-searchMatch-selected',
    selection: '.cm-selectionMatch',
    matching: '.cm-matchingBracket',
    nonmatching: '.cm-nonmatchingBracket',
    focusedMatching: '&.cm-focused .cm-matchingBracket',
    focusedNonmatching: '&.cm-focused .cm-nonmatchingBracket',
};
const hostLayers = {
    base: {
        search: {background: '20406080', outline: [3, 'e09030ff']},
        selection: {background: '305070b0'},
        matching: {background: '508030ff', outline: [1, '805030ff']},
        nonmatching: {background: 'a05030ff', outline: [2, 'e09030ff']},
    },
    specific: {
        selectedSearch: {background: '705060c0'},
        focusedMatching: {background: '406080ff'},
        focusedNonmatching: {background: '804060ff'},
    },
    partial: {
        selectedSearch: {outline: null},
        selection: {background: '00000000'},
        focusedMatching: {outline: [2, '807040ff']},
        focusedNonmatching: {outline: null},
    },
    split: {search: {background: '708030c0'}},
};
const extensions = {theme: oneDarkTheme};
for (const [name, rules] of Object.entries(hostLayers)) {
    extensions[name] = EditorView.theme(Object.fromEntries(Object.entries(rules).map(([role, paint]) => [
        selectors[role], {
            ...(paint.background === undefined ? {} : {backgroundColor: `#${paint.background}`}),
            ...(paint.outline === undefined ? {} : {outline: paint.outline === null
                ? 'none' : `${paint.outline[0]}px solid #${paint.outline[1]}`}),
        },
    ])));
}
const samples = {
    search: 'cm-searchMatch', selectedSearch: 'cm-searchMatch cm-searchMatch-selected',
    selection: 'cm-selectionMatch', matching: 'cm-matchingBracket', nonmatching: 'cm-nonmatchingBracket',
};
const source = '一 🦀 abcde';
const selection = {anchor: '一 🦀'.length, head: 0};
const offset = source.length - Object.keys(samples).length;
const decorations = EditorView.decorations.of(Decoration.set(Object.entries(samples).map(([role, classes], i) =>
    Decoration.mark({class: `${classes} fixture-${role}`}).range(offset + i, offset + i + 1))));
const slot = new Compartment();
const view = new EditorView({doc: source, selection, parent: document.body,
    extensions: [decorations, slot.of([]), syntaxHighlighting(oneDarkHighlightStyle)]});
const peer = new EditorView({doc: source, parent: document.body, extensions: [decorations]});
const keyword = view.dom.appendChild(document.createElement('span'));
keyword.className = highlightingFor(view.state, [tags.keyword]);
keyword.textContent = 'keyword';

function hex(css) {
    const [, r, g, b, alpha = 1] = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    return [r, g, b, Math.round(alpha * 255)].map(n => Number(n).toString(16).padStart(2, '0')).join('');
}
function paint(editor, sample) {
    const node = editor.contentDOM.querySelector(`.fixture-${sample}`);
    const css = getComputedStyle(node);
    if (css.outlineStyle !== 'none' && css.outlineStyle !== 'solid')
        throw new Error(`Unexpected outline: ${css.outlineStyle}`);
    return {background: hex(css.backgroundColor), outline: css.outlineStyle === 'none'
        ? null : [parseFloat(css.outlineWidth), hex(css.outlineColor)]};
}
function focus(on) {
    if (on) view.focus();
    else view.contentDOM.blur();
    // Apply the focus change without waiting for CodeMirror's focus timer.
    view.update([]);
    if (view.hasFocus !== on || view.dom.classList.contains('cm-focused') !== on)
        throw new Error(`Unexpected focus (wanted ${on})`);
}
const cases = [
    ['bare', []],
    ['stock', ['theme']],
    ['generalBefore', ['base', 'theme']],
    ['generalAfter', ['theme', 'base']],
    ['splitProperties', ['split', 'base', 'theme']],
    ['higherGeneral', ['theme', 'base:high']],
    ['lowerGeneral', ['base:low', 'theme']],
    ['specificAfter', ['base:high', 'theme', 'specific:low']],
    ['specificBefore', ['specific', 'theme', 'base']],
    ['specificAfterWithoutTheme', ['base:high', 'specific:low']],
    ['explicitResets', ['partial', 'base', 'theme']],
    ['lowPartial', ['base', 'theme', 'partial:low']],
    ['hostOnly', ['base']],
    ['restoreStock', ['theme']],
    ['removed', []],
];
const rows = [{source, selection: view.state.selection.toJSON(), hostLayers}];
try {
    const peerPaint = paint(peer, 'search');
    for (const [index, [name, layers]] of cases.entries()) {
        const focused = index % 2 === 0;
        focus(focused);
        view.dispatch({effects: slot.reconfigure(layers.map(layer => {
            const [name, level] = layer.split(':');
            return level ? Prec[level](extensions[name]) : extensions[name];
        }))});
        if (view.hasFocus !== focused) throw new Error('Reconfiguration changed the focus');
        const {anchor, head} = view.state.selection.main;
        if (view.state.doc.toString() !== source || anchor !== selection.anchor || head !== selection.head)
            throw new Error('Reconfiguration changed the document or selection');
        if (JSON.stringify(peerPaint) !== JSON.stringify(paint(peer, 'search')))
            throw new Error('Paint leaked into another editor');

        focus(false);
        const marks = Object.fromEntries(Object.keys(samples).map(key => [key, paint(view, key)]));
        focus(true);
        marks.focusedMatching = paint(view, 'matching');
        marks.focusedNonmatching = paint(view, 'nonmatching');
        rows.push({name, layers, dark: view.state.facet(EditorView.darkTheme), marks,
            root: hex(getComputedStyle(view.dom).backgroundColor), keyword: hex(getComputedStyle(keyword).color)});
    }
} finally {
    view.destroy();
    peer.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
