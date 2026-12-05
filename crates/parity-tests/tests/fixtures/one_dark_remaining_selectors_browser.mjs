// Capture with capture_browser_fixture.mjs, capture_static_browser_driver.mjs,
// and @codemirror/theme-one-dark,@codemirror/search. Chrome 158.0.8127.108 (macOS).
import {openSearchPanel, SearchQuery, search, setSearchQuery} from '@codemirror/search';
import {Compartment} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, drawSelection, dropCursor, getPanel, highlightActiveLine, showPanel} from '@codemirror/view';

const doc = 'one one\nlast line';
const host = EditorView.theme({
    '&': {backgroundColor: '#102938', color: '#f2e2b2'},
    '.cm-content': {caretColor: '#b13cff'},
    '.cm-cursor, .cm-dropCursor': {borderLeftColor: '#234567'},
    '.cm-selectionBackground': {backgroundColor: '#864342'},
    '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground': {backgroundColor: '#135432'},
    '.cm-content ::selection': {backgroundColor: '#165777'},
    '.cm-panels': {backgroundColor: '#2a1337', color: '#aabbcc'},
    '.cm-panels.cm-panels-top': {borderBottomColor: '#987654'},
    '.cm-panels.cm-panels-bottom': {borderTopColor: '#ab4321'},
    '.cm-activeLine': {backgroundColor: '#285577'},
    '.cm-searchMatch': {outline: '1px solid #920a11'},
});
const hiddenOutline = EditorView.theme({'.cm-searchMatch.cm-searchMatch-selected': {outline: 'none'}});
const panel = top => view => {
    const dom = view.dom.ownerDocument.createElement('div');
    dom.textContent = top ? 'Top' : 'Bottom';
    return {dom, top};
};
const top = panel(true), bottom = panel(false);
function open(root, styles, drawn) {
    const features = drawn ? [drawSelection({cursorBlinkRate: 0, drawRangeCursor: true}), dropCursor(),
        search(), showPanel.of(top), showPanel.of(bottom), highlightActiveLine()] : [];
    const view = new EditorView({root, parent: root.body, doc, selection: {anchor: 0, head: 3},
        extensions: [features, styles]});
    if (drawn) {
        openSearchPanel(view);
        view.dispatch({effects: setSearchQuery.of(new SearchQuery({search: 'one'}))});
    }
    return view;
}
function paint(view, native, outside) {
    const win = view.root.defaultView;
    const css = (node, pseudo) => {
        if (!node) throw Error('Stock element is missing');
        return win.getComputedStyle(node, pseudo);
    };
    const style = sel => css(view.dom.querySelector(sel));
    const surface = s => [s.backgroundColor, s.color];
    const rect = '.cm-selectionLayer .cm-selectionBackground';
    outside.focus();
    view.dispatch({});
    view.measure();
    if (view.dom.classList.contains('cm-focused')) throw Error('Did not blur');
    const selection = style(rect).backgroundColor;
    view.focus();
    view.dispatch({});
    view.measure();
    if (!view.hasFocus || style('.cm-cursor-primary').display === 'none') {
        throw Error(`No drawn caret: ${view.hasFocus}, ${view.dom.className}`);
    }
    const focusedSelection = style(rect).backgroundColor;
    const cursor = style('.cm-cursor-primary').borderLeftColor;
    const {left, top: y1, bottom: y2} = view.coordsAtPos(4);
    const clientY = (y1 + y2) / 2;
    if (view.posAtCoords({x: left, y: clientY}) !== 4) throw Error('Bad drag target');
    view.contentDOM.dispatchEvent(new win.DragEvent('dragover', {bubbles: true, cancelable: true,
        clientX: left, clientY}));
    view.measure();
    const drop = style('.cm-dropCursor').borderLeftColor;
    view.contentDOM.dispatchEvent(new win.DragEvent('dragleave', {bubbles: true, relatedTarget: outside}));
    native.focus();
    native.measure();
    if (!native.hasFocus || native.dom.querySelector('.cm-selectionBackground')) throw Error('No native selection');
    const nativeSelection = css(native.contentDOM.querySelector('.cm-line'), '::selection').backgroundColor;
    const nativeCaret = css(native.contentDOM).caretColor;
    const panelPaint = (factory, edge) => {
        const s = css(getPanel(view, factory).dom.parentElement);
        return [...surface(s), s[`border${edge}Width`], s[`border${edge}Color`]];
    };
    const find = sel => {
        const s = style(sel);
        if (s.outlineStyle === 'none') return [s.backgroundColor, null, null];
        if (s.outlineStyle !== 'solid') throw Error(`Unexpected Find outline: ${s.outlineStyle}`);
        return [s.backgroundColor, s.outlineWidth, s.outlineColor];
    };
    outside.focus();
    for (const editor of [view, native]) {
        editor.dispatch({});
        const {anchor, head} = editor.state.selection.main;
        if (editor.state.doc.toString() !== doc || anchor !== 0 || head !== 3) throw Error('Editor changed');
    }
    return {
        root: surface(css(view.dom)), nativeCaret, nativeSelection, cursor, drop, selection, focusedSelection,
        top: panelPaint(top, 'Bottom'), bottom: panelPaint(bottom, 'Top'),
        activeLine: style('.cm-line.cm-activeLine').backgroundColor,
        find: find('.cm-searchMatch:not(.cm-searchMatch-selected)'),
        selectedFind: find('.cm-searchMatch.cm-searchMatch-selected'),
    };
}

const rows = [];
for (const hostFirst of [true, false]) {
    const frame = document.body.appendChild(document.createElement('iframe'));
    frame.width = 600;
    frame.height = 400;
    const root = frame.contentDocument;
    const outside = root.body.appendChild(root.createElement('button'));
    outside.textContent = 'Outside';
    const first = hostFirst ? [host, oneDarkTheme] : [oneDarkTheme, host];
    const second = [...first].reverse();
    const aSlot = new Compartment(), nativeSlot = new Compartment();
    const a = open(root, aSlot.of(first), true);
    const native = open(root, nativeSlot.of(first), false);
    const record = step => rows.push({hostFirst, step, ...paint(a, native, outside)});
    const stable = action => {
        const prior = [a, native].map(view => [view.state, view.dom.className]);
        const result = action();
        if ([a, native].some((view, i) => view.state !== prior[i][0] || view.dom.className !== prior[i][1])) {
            throw Error('Peer changed state or classes');
        }
        return result;
    };
    record('opens');
    const other = document.body.appendChild(document.createElement('iframe'));
    const isolated = stable(() => open(other.contentDocument, second, true));
    record('independent peer joins');
    stable(() => { isolated.destroy(); other.remove(); });
    const b = stable(() => open(root, second, true));
    record('peer joins');
    stable(() => b.destroy());
    record('peer closes');
    const c = stable(() => open(root, first, true));
    record('peer remounts');
    stable(() => c.destroy());
    record('remounted peer closes');
    a.dispatch({effects: aSlot.reconfigure(second)});
    native.dispatch({effects: nativeSlot.reconfigure(second)});
    record('A reorders');
    a.dispatch({effects: aSlot.reconfigure(host)});
    native.dispatch({effects: nativeSlot.reconfigure(host)});
    record('theme removed');
    a.dispatch({effects: aSlot.reconfigure(first)});
    native.dispatch({effects: nativeSlot.reconfigure(first)});
    record('theme restored');
    a.dispatch({effects: aSlot.reconfigure([first, hiddenOutline])});
    record('selected outline hidden');
    const d = stable(() => open(root, second, true));
    record('peer joins with selected outline hidden');
    d.destroy();
    a.destroy();
    native.destroy();
    frame.remove();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
