// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
import {Compartment} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, gutter, highlightActiveLineGutter, lineNumbers} from '@codemirror/view';

const doc = 'first\nsecond\nthird';
const host = EditorView.theme({'.cm-activeLineGutter': {backgroundColor: '#2468ac'}});
const dark = EditorView.theme({}, {dark: true});
const lightCustom = EditorView.theme({
    '.cm-gutters': {color: '#123456', backgroundColor: '#abcdef80',
        borderLeftColor: '#987654', borderRightColor: '#654321'},
    '.cm-activeLineGutter': {color: '#f6d7c8', backgroundColor: 'transparent'},
});
const hostFirst = [host, oneDarkTheme], themeFirst = [oneDarkTheme, host];
const features = [lineNumbers(), gutter({side: 'after', renderEmptyElements: true}),
    highlightActiveLineGutter()];
const open = (parent, dir, styles) => new EditorView({parent, doc, selection: {anchor: 6},
    extensions: [features, EditorView.editorAttributes.of({dir}), styles]});
// Separate documents also have separate adopted stylesheets.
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
function paint(view, dir) {
    view.measure();
    const {anchor, head} = view.state.selection.main;
    if (view.state.doc.toString() !== doc || anchor !== 6 || head !== 6) {
        throw Error('Unexpected document or selection');
    }
    const sides = ['before', 'after'].map(side => view.dom.querySelector(`.cm-gutters-${side}`));
    if ((sides[0].getBoundingClientRect().left < sides[1].getBoundingClientRect().left) !== (dir === 'ltr')) {
        throw Error(`Unexpected gutter order: ${dir}`);
    }
    return sides.map((side, index) => {
        const [a, ...extra] = side.querySelectorAll('.cm-activeLineGutter');
        const ordinary = side.querySelector('.cm-gutterElement:not(.cm-activeLineGutter):not([style*="visibility"])');
        if (!a || extra.length || !ordinary || (index === 0 && (a.textContent !== '2' || ordinary.textContent !== '1'))) {
            throw Error('Missing stock gutter rows');
        }
        const css = el => el.ownerDocument.defaultView.getComputedStyle(el);
        const surface = css(side), active = css(a), inactive = css(ordinary);
        if (rgba(inactive.backgroundColor) !== 0 || inactive.color !== surface.color) {
            throw Error('Unexpected ordinary row paint');
        }
        return [rgba(surface.backgroundColor), rgba(surface.color), rgba(active.backgroundColor),
            rgba(active.color), stroke(surface, 'Left'), stroke(surface, 'Right')];
    });
}

const rows = [];
for (const [order, first, second] of [
    ['host first', hostFirst, themeFirst], ['theme first', themeFirst, hostFirst],
]) for (const dir of ['ltr', 'rtl']) {
    const shared = frame(), independent = frame();
    const parent = shared.contentDocument.body;
    const slot = new Compartment();
    const a = open(parent, dir, slot.of(first));
    const c = open(independent.contentDocument.body, dir, first);
    const original = a.state, classes = a.dom.className;
    const record = (step, peer) => rows.push({order, dir, step, a: paint(a, dir),
        ...(peer ? {peer: paint(peer, dir)} : {})});
    record('opens');
    const b = open(parent, dir, second);
    record('peer joins', b);
    b.destroy();
    record('peer closes', c);
    const remounted = open(parent, dir, first);
    record('peer remounts', remounted);
    remounted.destroy();
    record('remounted peer closes');
    if (a.state !== original || a.dom.className !== classes) throw Error('Editor A changed');
    for (const [step, styles] of [
        ['A remounts', second], ['theme only', oneDarkTheme], ['light custom', lightCustom],
        ['dark stock', dark], ['light stock', []],
    ]) {
        a.dispatch({effects: slot.reconfigure(styles)});
        record(step);
    }
    a.destroy();
    c.destroy();
    shared.remove();
    independent.remove();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
