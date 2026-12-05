import {Compartment, Prec} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, highlightActiveLine, showPanel, showTooltip} from '@codemirror/view';

const doc = '\ud83d\ude00\n\ud800x\udc00';
const units = Array.from({length: doc.length}, (_, i) => doc.charCodeAt(i));
const head = 1;
const panel = top => showPanel.of(() => ({dom: document.createElement('div'), top}));
const widgets = [highlightActiveLine(), panel(true), panel(false), showTooltip.of({
    pos: 0, create: () => ({dom: document.createElement('div')}),
})];
const layers = {
    theme: oneDarkTheme,
    host: EditorView.theme({
        '&': {color: '#2468ac'},
        '.cm-activeLine': {backgroundColor: '#44668880'},
        '.cm-panels': {backgroundColor: '#324543'},
        '.cm-tooltip': {backgroundColor: '#663947'},
    }),
    fill: EditorView.theme({'&': {backgroundColor: 'transparent'}}),
    editor: EditorView.theme({'&': {color: '#b9d880'}}),
    top: EditorView.theme({'.cm-panels.cm-panels-top': {backgroundColor: '#375777'}}),
    peer: EditorView.theme({'.cm-tooltip': {color: '#eeee66'}}),
};
const extensions = names => names.map(name => {
    const [layer, prec] = name.split(':');
    return prec ? Prec[prec](layers[layer]) : layers[layer];
});
const open = (slot, names) => new EditorView({doc, selection: {anchor: head}, parent: document.body,
    extensions: [...widgets, slot.of(extensions(names))]});
const configure = (view, slot, names) => view.dispatch({effects: slot.reconfigure(extensions(names))});

function color(view, selector, property = 'backgroundColor') {
    const el = selector ? view.dom.querySelector(selector) : view.dom;
    const css = getComputedStyle(el)[property];
    const match = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    if (!match) throw Error(`Not an RGB color: ${css}`);
    return [match[1], match[2], match[3], Math.round(Number(match[4] ?? 1) * 255)]
        .reduce((rgba, byte) => rgba * 256 + Number(byte), 0);
}
function check(view) {
    if (view.state.doc.toString() !== doc || view.state.selection.main.anchor !== head ||
        view.state.selection.main.head !== head) throw Error('Document or selection changed');
    view.measure();
}
function tooltip(view) {
    check(view);
    return [color(view, '.cm-tooltip'), color(view, '.cm-tooltip', 'color')];
}

const rows = [{units, head}];
const slot = new Compartment();
const a = open(slot, []);
for (const applied of [
    ['theme'], ['host', 'theme'], ['theme', 'host'],
    ['theme', 'host:high', 'editor', 'fill:high', 'top:low'],
    ['host', 'editor:high', 'fill'],
]) {
    configure(a, slot, applied);
    check(a);
    rows.push({applied, dark: a.state.facet(EditorView.darkTheme),
        editor: [color(a, '', 'color'), color(a, '')],
        activeLine: color(a, '.cm-activeLine'),
        panels: [color(a, '.cm-panels-bottom'), color(a, '.cm-panels-top')],
        tooltip: color(a, '.cm-tooltip')});
}
a.destroy();

const leftSlot = new Compartment();
const left = open(leftSlot, ['host', 'theme']);
rows.push({step: 'open', a: tooltip(left)});
const right = open(new Compartment(), ['theme', 'host', 'peer']);
rows.push({step: 'join', a: tooltip(left), b: tooltip(right)});
right.destroy();
rows.push({step: 'close', a: tooltip(left)});
configure(left, leftSlot, ['host:high', 'theme']);
rows.push({step: 'same order', a: tooltip(left)});
configure(left, leftSlot, ['theme', 'host']);
configure(left, leftSlot, ['host', 'theme']);
rows.push({step: 'remount', a: tooltip(left)});
left.destroy();

globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
