// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
// Recorded with Chrome 158.0.8127.108 on macOS and SHA-512-verified npm pins.
import {Compartment} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, gutter, highlightActiveLineGutter, lineNumbers} from '@codemirror/view';

const doc = 'first\nsecond\nthird';
const host = EditorView.theme({'.cm-gutters': {
    backgroundColor: '#123456', color: '#f6d7c8',
    borderLeftColor: '#987654', borderRightColor: '#654321',
}});
const lightPeer = EditorView.theme({'.cm-gutters': {
    backgroundColor: '#abcdef80', color: '#315873',
    borderLeftColor: 'transparent', borderRightColor: '#cc2277',
}});
const rowText = EditorView.theme({'.cm-activeLineGutter': {color: '#fedcba'}});
const features = [lineNumbers(), gutter({side: 'after', renderEmptyElements: true}),
    highlightActiveLineGutter()];
const open = (root, styles) => new EditorView({root, parent: root.body, doc,
    selection: {anchor: 6}, extensions: [features, styles]});
const frame = () => document.body.appendChild(document.createElement('iframe'));

function rgba(css) {
    const [, r, g, b, a = 1] = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    return ((+r << 24) | (+g << 16) | (+b << 8) | Math.round(a * 255)) >>> 0;
}
function stroke(css, edge) {
    const width = parseFloat(css[`border${edge}Width`]);
    if (!width) return null;
    if (css[`border${edge}Style`] !== 'solid') throw Error(`Unexpected ${edge} separator`);
    return [width, rgba(css[`border${edge}Color`])];
}
function paint(view) {
    view.measure();
    const {anchor, head} = view.state.selection.main;
    if (view.state.doc.toString() !== doc || anchor !== 6 || head !== 6) throw Error('Editor changed');
    return ['before', 'after'].map(side => {
        const wrapper = view.dom.querySelector(`.cm-gutters-${side}`);
        const [active, ...extra] = wrapper.querySelectorAll('.cm-activeLineGutter');
        const inactive = wrapper.querySelector('.cm-gutterElement:not(.cm-activeLineGutter):not([style*="visibility"])');
        if (!active || extra.length || !inactive ||
            (side === 'before' && (active.textContent !== '2' || inactive.textContent !== '1'))) {
            throw Error(`Missing stock ${side} gutter rows`);
        }
        const css = el => view.root.defaultView.getComputedStyle(el);
        const surface = css(wrapper), a = css(active), i = css(inactive);
        if (i.color !== surface.color || rgba(i.backgroundColor) !== 0) throw Error('Ordinary row paint');
        return [rgba(surface.backgroundColor), rgba(surface.color), rgba(a.backgroundColor),
            rgba(a.color), stroke(surface, 'Left'), stroke(surface, 'Right')];
    });
}

const rows = [];
for (const [scenario, other] of [['one dark', oneDarkTheme], ['light edges', lightPeer]]) {
    for (const hostFirst of [true, false]) {
        const first = hostFirst ? [host, other] : [other, host];
        const second = [...first].reverse();
        const shared = frame(), isolated = frame();
        const slot = new Compartment();
        const a = open(shared.contentDocument, slot.of(first));
        const separate = open(isolated.contentDocument, first);
        const initial = a.state, classes = a.dom.className;
        const record = (step, peer) => rows.push({scenario, hostFirst, step, a: paint(a),
            ...(peer ? {peer: paint(peer)} : {})});
        record('opens');
        const b = open(a.root, second);
        record('peer joins', b);
        b.destroy();
        record('peer closes', separate);
        const remounted = open(a.root, first);
        record('peer remounts', remounted);
        remounted.destroy();
        record('remounted peer closes');
        if (a.state !== initial || a.dom.className !== classes) throw Error('Editor A changed');
        for (const [step, styles] of [
            ['A reorders', second],
            ['explicit active text', [...second, rowText]],
            ['host only', host],
            ['all themes removed', []],
        ]) {
            a.dispatch({effects: slot.reconfigure(styles)});
            record(step);
        }
        a.destroy();
        separate.destroy();
        shared.remove();
        isolated.remove();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
