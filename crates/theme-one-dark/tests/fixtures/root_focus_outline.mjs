// From the workspace root, use capture_browser_fixture.mjs with
// @codemirror/theme-one-dark and capture_static_browser_driver.mjs.
import {Compartment} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const dotted = EditorView.theme({'&.cm-focused': {outline: '3px dotted #ffd36b'}});
const solid = EditorView.theme({'&.cm-focused': {outline: '2px solid #9bc7ff'}});
const hidden = EditorView.theme({'&.cm-focused': {outline: 'none'}});
const slot = new Compartment();
const doc = '🦀 needle\nnext';
const selection = {anchor: 6, head: 2};
const rows = [];
const open = (parent, styles) => new EditorView({doc, parent, selection, extensions: styles});
const a = open(document.body, slot.of([oneDarkTheme, dotted, solid]));
const isolated = document.body.appendChild(document.createElement('iframe'));
function outline(view, focused = true) {
    if (focused) view.focus();
    view.dispatch({});
    const css = view.dom.ownerDocument.defaultView.getComputedStyle(view.dom);
    const {anchor, head} = view.state.selection.main;
    if (view.hasFocus !== focused || view.dom.classList.contains('cm-focused') !== focused ||
        view.state.doc.toString() !== doc || anchor !== 6 || head !== 2 || css.outlineOffset !== '0px') throw new Error('unexpected editor state');
    if (css.outlineStyle === 'none') return '-';
    const channels = /^rgb\((\d+), (\d+), (\d+)\)$/.exec(css.outlineColor);
    const color = channels.slice(1).map(value => Number(value).toString(16).padStart(2, '0')).join('');
    return `${css.outlineStyle}:${parseFloat(css.outlineWidth)}:${color}ff`;
}
function record(step, actual) { rows.push([step, ...Object.values(actual)].join('\t')); }
try {
    record('initial', {a: outline(a)});
    const b = open(document.body, [solid, dotted]);
    record('peer reverses declarations', {a: outline(a), b: outline(b), aBlurred: outline(a, false)});
    const c = open(isolated.contentDocument.body, [dotted, solid]);
    record('separate root', {c: outline(c)});
    c.destroy();
    const bare = open(document.body, []);
    record('declarations do not leak', {bare: outline(bare)});
    bare.destroy();
    b.destroy();
    record('after peer closes', {a: outline(a)});
    for (const [step, styles] of [
        ['explicit hidden', [hidden, oneDarkTheme, dotted]],
        ['removed', [oneDarkTheme]],
        ['remounted', [solid, dotted]],
    ]) {
        a.dispatch({effects: slot.reconfigure(styles)});
        record(step, {a: outline(a)});
    }
} finally {
    a.destroy();
    isolated.remove();
}
globalThis.nativeSupport = rows;
