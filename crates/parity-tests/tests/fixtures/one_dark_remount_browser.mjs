import {javascript} from '@codemirror/lang-javascript';
import {HighlightStyle, syntaxHighlighting} from '@codemirror/language';
import {Compartment} from '@codemirror/state';
import {oneDarkTheme, oneDarkHighlightStyle} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';
import {tags} from '@lezer/highlight';

const custom = syntaxHighlighting(HighlightStyle.define([{tag: tags.keyword, color: '#2468ac'}]));
const stock = syntaxHighlighting(oneDarkHighlightStyle);
const rows = [];
const text = 'const x = 0; // x';
function open(parent, layers) {
    const slot = new Compartment();
    const view = new EditorView({parent, doc: text, selection: {anchor: 0}, extensions: [javascript(), slot.of(layers)]});
    return {view, set: layers => view.dispatch({effects: slot.reconfigure(layers)})};
}
function measure(editor) {
    const {view} = editor;
    if (view.state.doc.toString() !== text || view.state.selection.main.anchor !== 0) throw Error('editor state changed');
    const token = [...view.contentDOM.querySelectorAll('span')].find(e => e.textContent === 'const');
    return {color: getComputedStyle(token).color, classes: token.className, dark: view.state.facet(EditorView.darkTheme)};
}
const a = open(document.body, [custom, stock, oneDarkTheme]);
rows.push({step: 'A opens', a: measure(a)});
const b = open(document.body, [stock, custom, oneDarkTheme]);
rows.push({step: 'B opens', a: measure(a), b: measure(b)});
a.set([custom, stock, oneDarkTheme]);
rows.push({step: 'A repeats same list', a: measure(a), b: measure(b)});
const before = a.view.state.facet(EditorView.styleModule);
a.set([oneDarkTheme, custom, stock]);
const after = a.view.state.facet(EditorView.styleModule);
if (!(before.length === 3 && before[0] === after[1] && before[1] === after[2] && before[2] === after[0])) throw Error('unexpected modules');
rows.push({step: 'A moves only the view module first', a: measure(a), b: measure(b)});
b.view.destroy();
rows.push({step: 'B closes', a: measure(a)});
a.view.destroy();
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
