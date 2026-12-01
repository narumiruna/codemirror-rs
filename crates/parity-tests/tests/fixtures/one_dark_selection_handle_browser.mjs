// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
import {Compartment} from '@codemirror/state';

// Exercise the pinned view's iOS code path in Chromium, not WebKit rendering.
Object.defineProperties(navigator, {
    vendor: {value: 'Apple Computer, Inc.'},
    maxTouchPoints: {value: 5},
});
const {EditorView, drawSelection} = await import('@codemirror/view');
const {oneDarkTheme} = await import('@codemirror/theme-one-dark');

const doc = 'alpha beta';
const selection = {anchor: 0, head: 5};
const host = document.body.appendChild(document.createElement('div'));
const theme = new Compartment(), draw = new Compartment();
const hostColor = '#246880', overrideColor = '#b28154';
host.style.color = hostColor;
const override = EditorView.theme({'&': {color: overrideColor}});
const withHandles = drawSelection();
const withoutHandles = drawSelection({iosSelectionHandles: false});
const view = new EditorView({doc, selection, parent: host, extensions: [theme.of([]), draw.of(withHandles)]});
const rows = [{doc, selection, hostColor, overrideColor}];
try {
    for (const [name, paint, drawing, count] of [
        ['light', [], withHandles, 2],
        ['one-dark', oneDarkTheme, withHandles, 2],
        ['editor-override', [override, oneDarkTheme], withHandles, 2],
        ['theme-removed', [], withHandles, 2],
        ['handles-disabled', oneDarkTheme, withoutHandles, 0],
        ['draw-removed', oneDarkTheme, [], 0],
    ]) {
        view.dispatch({effects: [theme.reconfigure(paint), draw.reconfigure(drawing)]});
        view.measure();
        const {anchor, head} = view.state.selection.main;
        if (view.state.doc.toString() !== doc || anchor !== selection.anchor || head !== selection.head) {
            throw new Error(`Unexpected document or selection: ${name}`);
        }
        const marks = [...view.dom.querySelectorAll('.cm-selectionLayer .cm-selectionHandle')];
        if (marks.length !== count) throw new Error(`Expected ${count} handles in ${name}, got ${marks.length}`);
        const handles = marks.map(mark => {
            const side = mark.classList.contains('cm-selectionHandle-start') ? 'start' : 'end';
            const stem = getComputedStyle(mark).backgroundColor;
            const knob = getComputedStyle(mark, '::before').backgroundColor;
            if (stem !== knob) throw new Error(`Knob does not inherit the ${side} stem color in ${name}`);
            return [side, stem];
        });
        rows.push({name, handles});
    }
} finally {
    view.destroy();
    host.remove();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
