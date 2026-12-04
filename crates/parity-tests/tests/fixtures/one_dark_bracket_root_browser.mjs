// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/language.
import {bracketMatching} from '@codemirror/language';
import {Compartment, EditorSelection, EditorState, Prec} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const stock = bracketMatching(), theme = Prec.lowest(oneDarkTheme);
const general = EditorView.theme({
    '.cm-matchingBracket': {backgroundColor: '#705060c0', outline: '2px solid #abcdef'},
    '.cm-nonmatchingBracket': {backgroundColor: '#804060ff', outline: '2px solid #fedcba'},
});
const matching = Prec.lowest(EditorView.theme({'&.cm-focused .cm-matchingBracket': {backgroundColor: '#2468ac80'}}));
const nonmatching = Prec.lowest(EditorView.theme({'&.cm-focused .cm-nonmatchingBracket': {backgroundColor: 'transparent'}}));
const doc = '() (]';
const selection = EditorSelection.create([1, 4].map(at => EditorSelection.cursor(at)));
const open = (parent, styles) => new EditorView({parent, doc, selection,
    extensions: [EditorState.allowMultipleSelections.of(true), styles]});
// Use separate documents. style-mod can share an adopted stylesheet among shadow roots in one document.
const isolatedBody = () => document.body.appendChild(document.createElement('iframe')).contentDocument.body;
function rgba(css) {
    const [, r, g, b, a = 1] = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    return ((+r << 24) | (+g << 16) | (+b << 8) | Math.round(a * 255)) >>> 0;
}
function focus(view, focused = true) {
    if (focused) view.focus();
    else view.contentDOM.blur();
    view.update([]);
}
function paint(view, focused = true) {
    if (view.hasFocus !== focused || view.dom.classList.contains('cm-focused') !== focused ||
        view.state.doc.toString() !== doc || !view.state.selection.eq(selection)) {
        throw Error('Unexpected focus, document, or selection');
    }
    return ['matching', 'nonmatching'].map((role, index) => {
        const marks = [...view.contentDOM.querySelectorAll(`.cm-${role}Bracket`)];
        if (marks.map(mark => mark.textContent).join('') !== (index ? '(]' : '()')) {
            throw Error(`Missing stock ${role} marks`);
        }
        const colors = marks.map(mark => {
            const css = mark.ownerDocument.defaultView.getComputedStyle(mark);
            if (css.outlineStyle !== 'none' && css.outlineStyle !== 'solid') throw Error(css.outlineStyle);
            return [rgba(css.backgroundColor), css.outlineStyle === 'none' ? null :
                [parseFloat(css.outlineWidth), rgba(css.outlineColor)]];
        });
        if (JSON.stringify(colors[0]) !== JSON.stringify(colors[1])) throw Error(`Unequal ${role} paint`);
        return colors[0];
    });
}

const rows = [];
for (const [name, parent, first, second] of [
    ['theme first', document.body, [theme, stock], [stock, theme]],
    ['stock first', isolatedBody(), [stock, theme], [theme, stock]],
    ['host first', isolatedBody(), [general, matching, nonmatching, theme, stock], [general, theme, matching, nonmatching, stock]],
]) {
    const slot = new Compartment();
    const a = open(parent, slot.of(first));
    focus(a);
    const original = a.state, classes = a.dom.className;
    const record = (step, data = {}) => rows.push({name, step, a: paint(a), ...data});
    record('opens');
    const b = open(parent, second);
    record('peer joins');
    b.destroy();
    record('peer closes');
    if (a.state !== original || a.dom.className !== classes) throw Error('Editor A changed');

    const c = open(isolatedBody(), first);
    focus(c);
    const isolated = paint(c);
    c.destroy();
    focus(a);
    record('independent root', {c: isolated});

    a.dispatch({effects: slot.reconfigure(second)});
    a.dispatch({effects: slot.reconfigure(first)});
    record('A remounts');
    if (name === 'host first') {
        focus(a, false);
        rows.push({name, step: 'A blurs', a: paint(a, false)});
        focus(a);
        const d = open(parent, [theme, stock]);
        focus(d);
        const unstyled = paint(d);
        d.destroy();
        focus(a);
        record('host still scoped', {d: unstyled});
    }
    a.dispatch({effects: slot.reconfigure([stock])});
    record('A drops theme and overrides');
    a.destroy();
}
// Reverse the same editor-scoped modules without changing A's state.
const paintA = EditorView.theme({
    '.cm-matchingBracket': {backgroundColor: '#705060c0', outline: '2px solid #abcdef'},
    '.cm-nonmatchingBracket': {backgroundColor: 'transparent', outline: 'none'},
});
const paintB = EditorView.theme({
    '.cm-matchingBracket': {backgroundColor: 'transparent', outline: 'none'},
    '.cm-nonmatchingBracket': {backgroundColor: '#804060ff', outline: '2px solid #fedcba'},
});
const outlineA = Prec.low(EditorView.theme({
    '&.cm-focused .cm-matchingBracket': {outline: 'none'},
    '&.cm-focused .cm-nonmatchingBracket': {outline: '1px solid #654321'},
}));
const outlineB = Prec.low(EditorView.theme({
    '&.cm-focused .cm-matchingBracket': {outline: '1px solid #123456'},
    '&.cm-focused .cm-nonmatchingBracket': {outline: 'none'},
}));
const first = [paintA, paintB, outlineA, outlineB, theme, stock];
const second = [paintB, paintA, outlineB, outlineA, theme, stock];
const parent = isolatedBody(), peerSlot = new Compartment(), targetSlot = new Compartment();
const a = open(parent, targetSlot.of(first));
const original = a.state;
function both(view) {
    focus(view, false);
    const blurred = paint(view, false);
    focus(view);
    const focused = paint(view);
    focus(view, false);
    return {blurred, focused};
}
const record = (step, other = {}) => rows.push({name: 'bracket paint', step, a: both(a), ...other});
record('opens');
const b = open(parent, peerSlot.of(second));
record('peer joins');
b.dispatch({effects: peerSlot.reconfigure(first)});
record('peer reverses order');
b.dispatch({effects: peerSlot.reconfigure(second)});
record('peer restores its order');
b.destroy();
record('peer closes');
if (a.state !== original) throw Error('Peer changed A state');
const c = open(isolatedBody(), first);
const d = open(parent, [theme, stock]);
record('independent root and unstyled peer', {c: both(c), d: both(d)});
c.destroy();
d.destroy();
a.dispatch({effects: targetSlot.reconfigure([theme, stock])});
record('A drops overrides');
a.destroy();

globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
