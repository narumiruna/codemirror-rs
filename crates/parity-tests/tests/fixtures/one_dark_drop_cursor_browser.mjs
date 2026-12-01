// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
import {Compartment, Prec} from '@codemirror/state';
import {syntaxHighlighting} from '@codemirror/language';
import {oneDark, oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, drawSelection, dropCursor} from '@codemirror/view';

const doc = 'drop here';
const anchor = 1;
const target = 5;
const hostColor = '754eabff';
const theme = new Compartment();
const drag = new Compartment();
const tracking = dropCursor();
const override = color => EditorView.theme({'.cm-dropCursor': {borderLeftColor: `#${color}`}});
const layers = {
    dark: EditorView.theme({}, {dark: true}),
    highlight: syntaxHighlighting(oneDarkHighlightStyle),
    stock: oneDarkTheme,
    combined: oneDark,
    high: Prec.high(override(hostColor)),
    low: Prec.low(override(hostColor)),
    clear: Prec.high(override('00000000')),
};
const outside = document.body.appendChild(document.createElement('button'));
outside.textContent = 'Outside editor';
const view = new EditorView({doc, selection: {anchor}, parent: document.body,
    extensions: [drawSelection({cursorBlinkRate: 0}), theme.of([]), drag.of(tracking)]});
const rows = [{doc, anchor, target, hostColor}];

function paint(selector) {
    const marker = view.scrollDOM.querySelector(selector);
    if (!marker) return null;
    const style = getComputedStyle(marker);
    if (style.display === 'none') return null;
    const match = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(style.borderLeftColor);
    if (!match || style.borderLeftStyle !== 'solid') throw Error(`Missing marker stroke: ${selector}`);
    return [match[1], match[2], match[3], Math.round(Number(match[4] ?? 1) * 255)]
        .map(channel => Number(channel).toString(16).padStart(2, '0')).join('');
}

function dragOver() {
    const {left, top, bottom} = view.coordsAtPos(target);
    const clientY = (top + bottom) / 2;
    if (view.posAtCoords({x: left, y: clientY}) !== target) throw Error('Unexpected drag position');
    view.contentDOM.dispatchEvent(new DragEvent('dragover', {
        bubbles: true, cancelable: true, clientX: left, clientY,
    }));
    view.measure();
}

try {
    const cases = [
        ['light', [], true, true, 'over'],
        ['dark-only', ['dark'], true],
        ['highlight-only', ['highlight'], true],
        ['theme', ['stock'], true],
        ['combined-blurred', ['combined'], false],
        ['lower-override', ['low', 'stock'], false],
        ['higher-override', ['stock', 'high'], false],
        ['transparent-override', ['stock', 'clear'], true],
        ['theme-removed', ['dark'], true],
        ['tracking-removed', ['stock'], true, false],
        ['tracking-restored', ['stock'], true, true, 'over'],
        ['drag-left', ['stock'], false, true, 'leave'],
    ];
    for (const [name, applied, focused, installed = true, event] of cases) {
        if (focused) view.focus();
        else outside.focus();
        view.dispatch({effects: [theme.reconfigure(applied.map(layer => layers[layer])),
            drag.reconfigure(installed ? tracking : [])]});
        view.measure();
        if (event === 'over') dragOver();
        if (event === 'leave') {
            view.contentDOM.dispatchEvent(new DragEvent('dragleave', {bubbles: true, relatedTarget: outside}));
        }
        if (view.hasFocus !== focused || view.state.doc.toString() !== doc ||
            view.state.selection.main.anchor !== anchor || view.state.selection.main.head !== anchor) {
            throw Error(`Unexpected editor state: ${name}`);
        }
        const drop = paint('.cm-dropCursor');
        if ((drop !== null) !== (installed && event !== 'leave')) throw Error(`Unexpected drop marker: ${name}`);
        rows.push({name, applied, focused, installed, event: event ?? null,
            dark: view.state.facet(EditorView.darkTheme), drop, caret: paint('.cm-cursor-primary')});
    }
} finally {
    view.destroy();
    outside.remove();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
