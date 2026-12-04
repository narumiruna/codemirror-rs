// Capture with capture_browser_fixture.mjs and @codemirror/view.
import {Compartment, EditorSelection, EditorState, Prec, Text} from '@codemirror/state';

Object.defineProperties(navigator, {
    vendor: {value: 'Apple Computer, Inc.'},
    maxTouchPoints: {value: 5},
});
const {EditorView, RectangleMarker, drawSelection, getDrawSelectionConfig, layer} = await import('@codemirror/view');

// Exercise the actual layer callbacks. Fixed synthetic measurements make the
// results independent of font metrics and browser shaping at surrogate edges.
RectangleMarker.forRange = (_view, className, range) => {
    if (range.empty) {
        if (range.head === 7) return [];
        const left = 10 * range.head + (range.assoc || 1);
        return [new RectangleMarker(className, left, 2, null, 8)];
    }
    return [new RectangleMarker(className, 10 * range.from, 2, 10 * (range.to - range.from), 8)];
};
const drawing = new Compartment();
const custom = layer({class: 'custom', above: true, markers: () => [], update: () => false});
const base = drawSelection({cursorBlinkRate: 900, drawRangeCursor: false});
const overlay = drawSelection({cursorBlinkRate: 100, drawRangeCursor: true});
const native = drawSelection({cursorBlinkRate: 0, iosSelectionHandles: false});
const doc = Text.of(['a😀b\r\n', '\ud800x', '\udc00z']);
const initial = EditorSelection.create([
    EditorSelection.range(4, 2),
    EditorSelection.cursor(7, -1),
    EditorSelection.range(10, 12),
], 0);
const view = new EditorView({
    doc, selection: initial, parent: document.body,
    extensions: [
        EditorState.allowMultipleSelections.of(true), custom, custom,
        drawing.of(base),
    ],
});
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const rows = [];
function capture(name) {
    view.measure();
    const bounding = el => [
        el.className, parseFloat(el.style.left), parseFloat(el.style.top),
        el.style.width ? parseFloat(el.style.width) : null, parseFloat(el.style.height),
    ];
    const layers = [...view.scrollDOM.querySelectorAll(':scope > .cm-layer')]
        .map(el => [['custom', 'cm-cursorLayer', 'cm-selectionLayer'].find(c => el.classList.contains(c)), Number(el.style.zIndex)])
        .sort((a, b) => a[0].localeCompare(b[0]));
    const cursors = [...view.dom.querySelectorAll('.cm-cursorLayer > div')].map(bounding);
    const selection = [...view.dom.querySelectorAll('.cm-selectionLayer > div')].map(bounding);
    rows.push({name, config: getDrawSelectionConfig(view.state), layers, cursors, selection,
        lines: view.state.doc.toJSON().map(units), ranges: view.state.selection.ranges.map(r => [r.anchor, r.head, r.assoc]),
        main: view.state.selection.mainIndex});
}
try {
    capture('base');
    view.dispatch({effects: drawing.reconfigure(Prec.high([base, overlay]))});
    capture('combined');
    view.dispatch({changes: {from: 2, insert: Text.of(['\udc00\n', ''])}});
    capture('split-pair');
    view.dispatch({effects: drawing.reconfigure(native)});
    capture('native-main');
    view.dispatch({effects: drawing.reconfigure([])});
    capture('removed');
    view.dispatch({effects: drawing.reconfigure(base)});
    capture('restored');
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
